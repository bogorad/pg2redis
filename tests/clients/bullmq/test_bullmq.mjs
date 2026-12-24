import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { createServer } from "node:http";
import Redis from "ioredis";
import { Queue, QueueEvents, Worker } from "bullmq";
import { createAdapter } from "@socket.io/redis-adapter";
import { Server as SocketIOServer } from "socket.io";
import { io as socketClient } from "socket.io-client";

const REDIS_SOCKET = process.env.REDIS_SOCKET;
const REDIS_HOST = process.env.REDIS_HOST || "127.0.0.1";
const REDIS_PORT = Number(process.env.REDIS_PORT || "6379");

function redisOptions(extra = {}) {
  return {
    ...(REDIS_SOCKET ? { path: REDIS_SOCKET } : { host: REDIS_HOST, port: REDIS_PORT }),
    ...extra,
  };
}

function bullConnection() {
  return redisOptions({ maxRetriesPerRequest: null });
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function once(emitter, event, timeout = 10000) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`Timed out waiting for ${event}`)), timeout);
    emitter.once(event, (...args) => {
      clearTimeout(timer);
      resolve(args.length === 1 ? args[0] : args);
    });
  });
}

async function closeQuietly(resource) {
  if (resource) {
    await resource.close().catch(() => {});
  }
}

async function testBullMQ() {
const suffix = `own-${Date.now()}`;
  const queueName = `bullmq-${suffix}`;
  const admin = new Redis(redisOptions());
  const queue = new Queue(queueName, { connection: bullConnection() });
  const events = new QueueEvents(queueName, { connection: bullConnection() });
  const completed = [];
  const eventPromise = once(events, "completed");
  events.on("completed", ({ jobId }) => completed.push(jobId));
  await Promise.all([queue.waitUntilReady(), events.waitUntilReady()]);

  let attempts = 0;
  const worker = new Worker(
    queueName,
    async (job) => {
      if (job.name === "retry" && attempts++ === 0) {
        throw new Error("retry once");
      }
      return { name: job.name, id: job.id };
    },
    { connection: bullConnection(), concurrency: 2 },
  );

  try {
    await worker.waitUntilReady();

    const basic = await queue.add("basic", { value: 1 });
    assert.deepEqual(await basic.waitUntilFinished(events, 10000), { name: "basic", id: basic.id });
    await eventPromise;

    const delayedAt = Date.now();
    const delayed = await queue.add("delayed", { value: 2 }, { delay: 250 });
    assert.deepEqual(await delayed.waitUntilFinished(events, 10000), { name: "delayed", id: delayed.id });
    assert.ok(Date.now() - delayedAt >= 180, "delayed job completed too early");

    const retry = await queue.add("retry", { value: 3 }, { attempts: 2 });
    assert.deepEqual(await retry.waitUntilFinished(events, 10000), { name: "retry", id: retry.id });
    assert.equal(attempts, 2, "retry job should run twice");

    await queue.pause();
    const paused = await queue.add("paused", { value: 4 });
    await sleep(250);
    assert.equal(await paused.getState(), "waiting");
    await queue.resume();
    assert.deepEqual(await paused.waitUntilFinished(events, 10000), { name: "paused", id: paused.id });

    let repeatRuns = 0;
    const repeatWorker = new Worker(
      queueName,
      async (job) => {
        if (job.name === "repeat") repeatRuns += 1;
        return { name: job.name, id: job.id };
      },
      { connection: bullConnection(), concurrency: 1 },
    );
    try {
      await repeatWorker.waitUntilReady();
      await queue.upsertJobScheduler(
        "repeat-scheduler",
        { every: 200 },
        { name: "repeat", data: { value: 5 }, opts: { removeOnComplete: true } },
      );
      for (let i = 0; i < 30 && repeatRuns < 2; i += 1) await sleep(100);
      assert.ok(repeatRuns >= 2, `repeat job ran ${repeatRuns} times`);
      await queue.removeJobScheduler("repeat-scheduler");
    } finally {
      await closeQuietly(repeatWorker);
    }

    const stalledName = `${queueName}-stalled`;
    const stalledQueue = new Queue(stalledName, { connection: bullConnection() });
    const stalledEvents = new QueueEvents(stalledName, { connection: bullConnection() });
    let stalledRuns = 0;
    const stalledWorker = new Worker(
      stalledName,
      async () => {
        stalledRuns += 1;
        if (stalledRuns === 1) {
          const end = Date.now() + 350;
          while (Date.now() < end) {}
        }
        return "stalled-recovered";
      },
      { connection: bullConnection(), lockDuration: 100, stalledInterval: 100, maxStalledCount: 2 },
    );
    try {
      await Promise.all([stalledWorker.waitUntilReady(), stalledEvents.waitUntilReady()]);
      const stalled = await stalledQueue.add("stalled", {});
      assert.equal(await stalled.waitUntilFinished(stalledEvents, 10000), "stalled-recovered");
      assert.ok(stalledRuns >= 2, `stalled job ran ${stalledRuns} times`);
    } finally {
      await closeQuietly(stalledWorker);
      await closeQuietly(stalledEvents);
      await closeQuietly(stalledQueue);
    }

    const drainQueueName = `${queueName}-drain`;
    const drainQueue = new Queue(drainQueueName, { connection: bullConnection() });
    const jobs = Array.from({ length: 8000 }, (_, index) => ({ name: "drain", data: { index } }));
    await drainQueue.addBulk(jobs);
    await drainQueue.drain(true);
    const drainCounts = await drainQueue.getJobCounts("wait", "paused", "delayed");
    assert.equal(drainCounts.wait, 0, `drain left waiting jobs: ${JSON.stringify(drainCounts)}`);
    assert.equal(drainCounts.paused, 0, `drain left paused jobs: ${JSON.stringify(drainCounts)}`);
    await closeQuietly(drainQueue);

    console.log(`BullMQ 6.7.12 passed add/process/delay/retry/pause/repeat/stalled/events and drain of 8000 jobs (${completed.length} completion events)`);
  } finally {
    await closeQuietly(worker);
    await closeQuietly(events);
    await closeQuietly(queue);
    await admin.quit();
  }
}

async function testSocketIOAdapter() {
  const pub1 = new Redis(redisOptions());
  const sub1 = new Redis(redisOptions());
  const pub2 = new Redis(redisOptions());
  const sub2 = new Redis(redisOptions());
  const http1 = createServer();
  const http2 = createServer();
  const io1 = new SocketIOServer(http1, { adapter: createAdapter(pub1, sub1) });
  const io2 = new SocketIOServer(http2, { adapter: createAdapter(pub2, sub2) });
  io1.on("connection", (socket) => socket.join("room"));
  io2.on("connection", (socket) => socket.join("room"));

  await Promise.all([
    new Promise((resolve) => http1.listen(30101, "127.0.0.1", resolve)),
    new Promise((resolve) => http2.listen(30102, "127.0.0.1", resolve)),
  ]);
  const client1 = socketClient("http://127.0.0.1:30101");
  const client2 = socketClient("http://127.0.0.1:30102");
  try {
    await Promise.all([once(client1, "connect"), once(client2, "connect")]);
    const received = once(client2, "adapter-event");
    io1.to("room").emit("adapter-event", { source: "server-1" });
    assert.deepEqual(await received, { source: "server-1" });
    console.log("Socket.IO Redis adapter passed with two servers");
  } finally {
    client1.disconnect();
    client2.disconnect();
    await new Promise((resolve) => io1.close(resolve));
    await new Promise((resolve) => io2.close(resolve));
    await Promise.all([pub1.quit(), sub1.quit(), pub2.quit(), sub2.quit()]);
  }
}

async function testBlockingWakeupsAndRedisPrimitives() {
  const blocker = new Redis(redisOptions());
  const writer = new Redis(redisOptions());
  const watched = new Redis(redisOptions());
  try {
    const wake = async (label, wait, write) => {
      const key = `wake:${label}`;
      await writer.del(key);
      const started = Date.now();
      const pending = wait(blocker, key);
      await sleep(100);
      await write(writer, key);
      const result = await pending;
      assert.ok(Date.now() - started < 2000, `${label} wake-up was slow`);
      return result;
    };

    assert.deepEqual(
      await wake("push", (client, key) => client.blpop(key, 5), (client, key) => client.rpush(key, "push")),
      ["wake:push", "push"],
    );
    assert.deepEqual(
      await wake(
        "script",
        (client, key) => client.blpop(key, 5),
        (client, key) => client.eval("return redis.call('RPUSH', KEYS[1], 'script')", 1, key),
      ),
      ["wake:script", "script"],
    );
    assert.deepEqual(
      await wake(
        "multi",
        (client, key) => client.blpop(key, 5),
        (client, key) => client.multi().rpush(key, "multi").exec(),
      ),
      ["wake:multi", "multi"],
    );

    await watched.set("watch:key", "one");
    await watched.watch("watch:key");
    await writer.set("watch:key", "two");
    assert.equal(await watched.multi().set("watch:key", "three").exec(), null);

    await watched.watch("watch:key");
    assert.ok(await watched.multi().set("watch:key", "four").exec());

    await watched.watch("watch:key");
    await watched.unwatch();
    await writer.set("watch:key", "five");
    assert.ok(await watched.multi().set("watch:key", "six").exec());

    await watched.watch("watch:key");
    await writer.eval("return redis.call('SET', KEYS[1], 'script-change')", 1, "watch:key");
    assert.equal(await watched.multi().set("watch:key", "seven").exec(), null);

    await writer.del("bits");
    assert.deepEqual(
      await writer.bitfield("bits", "SET", "u8", "0", "7", "GET", "u8", "0", "INCRBY", "u8", "0", "1"),
      [0, 7, 8],
    );
    assert.deepEqual(await writer.bitfield_ro("bits", "GET", "u8", "0"), [8]);
    console.log("Blocking push/script/MULTI wake-ups, WATCH, and BITFIELD passed");
  } finally {
    await Promise.all([blocker.quit(), writer.quit(), watched.quit()]);
  }
}

// Random text: a repeated letter compresses to a small index entry and hides the btree limit.
function randomText(length) {
  return randomBytes(length / 2).toString("hex");
}

async function testReviewEdges() {
  const r = new Redis(redisOptions());
  const other = new Redis(redisOptions());
  try {
    const big = randomText(100000);
    await r.del("review:set", "review:zset", "review:bits", "review:watch");
    assert.equal(await r.sadd("review:set", big), 1);
    assert.equal(await r.sismember("review:set", big), 1);
    assert.equal(await r.zadd("review:zset", 1, big), 1);
    assert.equal(await r.zscore("review:zset", big), "1");

    assert.equal(await r.zincrby("review:zset", 2, big), "3");
    assert.equal(await r.zincrby("review:zset", 4, big), "7");
    assert.equal(await r.zscore("review:zset", big), "7");
    assert.equal(await r.zadd("review:zset", 9, big), 0);
    assert.equal(await r.zscore("review:zset", big), "9");

    await assert.rejects(
      () => r.bitfield("review:bits", "SET", "u8", "4294967296", "1"),
      /out of range/i,
    );
    assert.equal(await r.ping(), "PONG");

    await r.xadd("review:stream", "*", "field", "value");
    const resp2 = new Redis(redisOptions({ protocol: 2 }));
    try {
      const oldReply = await resp2.xread("STREAMS", "review:stream", "0");
      assert.equal(oldReply[0][0], "review:stream");
      assert.equal((await r.xread("STREAMS", "review:stream", "0"))[0][0], "review:stream");
      assert.deepEqual(
        await r.eval("local x=redis.call('XREAD','STREAMS',KEYS[1],'0'); return {#x,type(x[1])}", 1, "review:stream"),
        [1, "table"],
      );
    } finally {
      await resp2.quit();
    }

    await r.set("review:watch", "one", "PX", 50);
    await r.watch("review:watch");
    await sleep(100);
    assert.equal(await r.multi().set("review:watch", "two").exec(), null);

    await r.set("review:discard", "one");
    await r.watch("review:discard");
    await r.call("MULTI");
    await r.set("review:discard", "three");
    await r.discard();
    await other.set("review:discard", "four");
    assert.ok(await r.multi().set("review:discard", "five").exec());
    console.log("Large members, ZINCRBY, XREAD, BITFIELD limit, WATCH expiry, and DISCARD passed");
  } finally {
    await Promise.all([r.quit(), other.quit()]);
  }
}

async function testScriptsAndTransactions() {
  const r = new Redis(redisOptions());
  try {
    await r.del("script:h", "script:e", "script:n");
    const hget = "return redis.call('HGET', KEYS[1], 'f')";
    const piped = await r.pipeline().hset("script:h", "f", "1").eval(hget, 1, "script:h").exec();
    assert.equal(piped[1][1], "1", "a script must see an earlier write of its pipeline");
    const multi = await r.multi().hset("script:h", "f", "2").eval(hget, 1, "script:h").exec();
    assert.equal(multi[1][1], "2", "a script must see an earlier write of its MULTI");

    await assert.rejects(() => r.eval("return redis.call('NOSUCH')", 0));
    // This member is too long for a btree entry, the field name too: PostgreSQL raises an ERROR.
    const long = randomText(8000);
    await r.eval("return redis.call('HSET', KEYS[1], ARGV[1], '1')", 1, "script:e", long).catch(() => {});
    assert.equal(await r.hset("script:n", "f", "1"), 1);
    assert.equal(await r.eval(hget, 1, "script:n"), "1", "scripts must work after an error");

    assert.deepEqual(
      await r.eval("local ok, e = pcall(redis.call, 'NOSUCH'); return {tostring(ok), type(e)}", 0),
      ["false", "string"],
    );
    console.log("Scripts in a pipeline and in MULTI, and errors in scripts passed");
  } finally {
    await r.quit();
  }
}

// Counts completions, not only calls of the processor: a lost lock lets the processor run
// but the job does not complete.
async function testConcurrentQueues(queueCount, workersPerQueue, jobsPerQueue) {
  const connection = bullConnection();
  const queues = [];
  const workers = [];
  const total = queueCount * jobsPerQueue;
  const runs = new Map();
  const errors = [];
  let completed = 0;
  try {
    for (let queueIndex = 0; queueIndex < queueCount; queueIndex += 1) {
      const name = `concurrent-${Date.now()}-${queueIndex}`;
      const queue = new Queue(name, { connection });
      queues.push(queue);
      await queue.addBulk(Array.from({ length: jobsPerQueue }, (_, index) => ({ name: "job", data: { index } })));
      for (let workerIndex = 0; workerIndex < workersPerQueue; workerIndex += 1) {
        const worker = new Worker(
          name,
          async (job) => {
            const id = `${name}:${job.id}`;
            runs.set(id, (runs.get(id) || 0) + 1);
          },
          { connection, concurrency: 5 },
        );
        worker.on("completed", () => { completed += 1; });
        worker.on("failed", (_, error) => errors.push(error.message));
        worker.on("error", (error) => errors.push(error.message));
        workers.push(worker);
      }
    }
    for (let i = 0; i < 600 && completed < total && errors.length === 0; i += 1) await sleep(100);
    await sleep(500);
    assert.deepEqual(errors.slice(0, 3), []);
    assert.equal(completed, total, `expected ${total} completed jobs, got ${completed}`);
    assert.equal(runs.size, total);
    assert.deepEqual([...runs].filter(([, count]) => count !== 1), [], "each job must run exactly once");
    console.log(`${queueCount} queues x ${workersPerQueue} workers, concurrency 5: ${total} jobs exactly once`);
  } finally {
    await Promise.all(workers.map((worker) => worker.close(true).catch(() => {})));
    await Promise.all(queues.map((queue) => closeQuietly(queue)));
  }
}

await testBullMQ();
await testBlockingWakeupsAndRedisPrimitives();
await testReviewEdges();
await testScriptsAndTransactions();
await testConcurrentQueues(1, 1, 2000);
await testConcurrentQueues(19, 3, 200);
await testSocketIOAdapter();
console.log("PASS: BullMQ 6.7.12, ioredis 6.1.1, and Socket.IO Redis adapter tests succeeded");
