import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import Redis from "ioredis";

const host = process.env.REDIS_HOST || "127.0.0.1";
const port = Number(process.env.REDIS_PORT || "6379");
const connection = { host, port };
const rejectUtf8 = process.env.REJECT_UTF8 === "1";

async function deleteScan(redis, command, key, fieldCommand, pattern) {
  let cursor = "0";
  let seen = 0;
  do {
    const reply = command === "scan"
      ? await redis.scan(cursor, "MATCH", pattern, "COUNT", 1000)
      : await redis[command](key, cursor, "MATCH", pattern, "COUNT", 1000);
    cursor = reply[0];
    const values = command === "hscan" ? reply[1].filter((_, index) => index % 2 === 0) :
      command === "zscan" ? reply[1].filter((_, index) => index % 2 === 0) : reply[1];
    seen += values.length;
    if (command === "hscan") {
      if (values.length) await redis.hdel(key, ...values);
    } else if (command === "sscan") {
      if (values.length) await redis.srem(key, ...values);
    } else if (command === "zscan") {
      if (values.length) await redis.zrem(key, ...values);
    } else if (values.length) {
      await redis.del(...values);
    }
  } while (cursor !== "0");
  return seen;
}

async function testScans(redis) {
  await redis.flushall();
  const keys = Array.from({ length: 5000 }, (_, index) => [`scan:${index}`, "1"]);
  const seed = redis.pipeline();
  for (const [key, value] of keys) seed.set(key, value);
  await seed.exec();
  assert.equal(await deleteScan(redis, "scan", null, "del", "scan:*"), 5000);
  assert.equal(await redis.dbsize(), 0);

  const fields = Array.from({ length: 5000 }, (_, index) => [`f:${index}`, "1"]);
  await redis.hset("scan:h", ...fields.flat());
  assert.equal(await deleteScan(redis, "hscan", "scan:h", "hdel", "f:*"), 5000);
  assert.equal(await redis.hlen("scan:h"), 0);

  await redis.sadd("scan:s", ...fields.map(([field]) => field));
  assert.equal(await deleteScan(redis, "sscan", "scan:s", "srem", "f:*"), 5000);
  assert.equal(await redis.scard("scan:s"), 0);

  await redis.zadd("scan:z", ...fields.flatMap(([field], index) => [index, field]));
  assert.equal(await deleteScan(redis, "zscan", "scan:z", "zrem", "f:*"), 5000);
  assert.equal(await redis.zcard("scan:z"), 0);

  await redis.mset("old:0", "1", "old:1", "1", "old:2", "1");
  const oldCursor = await redis.scan("5", "MATCH", "old:*", "COUNT", 1000);
  assert.equal(oldCursor[0], "0");
  assert.deepEqual(oldCursor[1].sort(), ["old:0", "old:1", "old:2"]);
}

async function testUtf8AndPatterns(redis) {
  await redis.flushall();
  const invalid = Buffer.from([0xff, 0xfe]);
  if (rejectUtf8) {
    await assert.rejects(() => redis.get(invalid), /UTF-8/i);
  }
  await redis.set("utf8:key", "unchanged");
  if (rejectUtf8) {
    await assert.rejects(() => redis.hset("utf8:key", invalid, "x"), /UTF-8/i);
  }
  await redis.sadd("utf8:set", "keep");
  if (rejectUtf8) {
    await assert.rejects(() => redis.sadd("utf8:set", invalid), /UTF-8/i);
  }
  assert.equal(await redis.get("utf8:key"), "unchanged");
  assert.deepEqual(await redis.smembers("utf8:set"), ["keep"]);

  const binary = randomBytes(64);
  assert.deepEqual(await redis.set("binary:value", binary).then(() => redis.getBuffer("binary:value")), binary);
  await redis.setex("binary:setex", 60, binary);
  assert.deepEqual(await redis.getBuffer("binary:setex"), binary);
  if (rejectUtf8) {
    const queued = await redis.multi().hset("utf8:multi", "f", invalid).hset("utf8:multi", "g", "1").exec();
    assert.match(queued[0][0].message, /UTF-8/i);
    assert.deepEqual(await redis.hgetall("utf8:multi"), { g: "1" });
  }
  const channel = Buffer.from("binary:channel");
  const message = randomBytes(32);
  const subscriber = new Redis(connection);
  const received = new Promise((resolve) => subscriber.once("messageBuffer", (_, value) => resolve(value)));
  await subscriber.subscribe(channel);
  await redis.publish(channel, message);
  assert.deepEqual(await received, message);
  await subscriber.quit();
  assert.deepEqual(await redis.evalBuffer("return ARGV[1]", 0, binary), binary);

  const longKey = "a".repeat(34);
  await redis.set(longKey, "1");
  const started = performance.now();
  assert.deepEqual(await redis.keys("*a*a*a*a*a*a*a*a*a*b"), []);
  assert.ok(performance.now() - started < 50, "adversarial glob was too slow");
  await redis.flushall();
  const names = ["", "*", "a", "b", "d", "abc", "axc", "star1", "[a", "a\\"];
  for (const name of names) await redis.set(name, "1");
  const expected = {
    "*": names,
    "?": ["*", "a", "b", "d"],
    "[a-c]": ["a", "b"],
    "[^a]": ["*", "b", "d"],
    "\\*": ["*"],
    "": [""],
    "star*": ["star1"],
    "a?c": ["abc", "axc"],
    "a*c": ["abc", "axc"],
    "[ab": ["a", "b"],
    "a\\": ["a\\"],
  };
  for (const [pattern, keys] of Object.entries(expected)) {
    assert.deepEqual((await redis.keys(pattern)).sort(), [...keys].sort(), `KEYS ${pattern}`);
  }
}

const redis = new Redis(connection);
try {
  await testScans(redis);
  await testUtf8AndPatterns(redis);
  console.log("PASS: scan deletion, UTF-8 validation, binary exceptions, and glob patterns");
} finally {
  await redis.quit();
}
