# frozen_string_literal: true

# kiq.rb <port>: Sidekiq 8.1.7 with cron and limit_fetch, and the commands of the Rails cache
# store and ActionCable. Exit status 1 if a value is wrong. It deletes all data of the server.
$stdout.sync = true
require "sidekiq"
require "sidekiq/api"
require "sidekiq/embedded"
require "sidekiq/metrics/query"
require "sidekiq-cron"
require "sidekiq-limit_fetch"
require "redis"
require "logger"
require "securerandom"

URL = "redis://#{ENV.fetch("REDIS_HOST", "127.0.0.1")}:#{ARGV[0] || ENV.fetch("REDIS_PORT", "6379")}"
DONE = Queue.new
LOCK = Mutex.new
FAILED = []
$running = 0
$most = 0

class Job
  include Sidekiq::Job
  sidekiq_options queue: "default"
  def perform(value) = DONE << value
end

class Bad
  include Sidekiq::Job
  sidekiq_options retry: 3
  def perform(_text) = raise("boom")
end

class Limited
  include Sidekiq::Job
  sidekiq_options queue: "geo"
  def perform(value)
    LOCK.synchronize { $most = [$most, $running += 1].max }
    sleep 0.05
    LOCK.synchronize { $running -= 1 }
    DONE << value
  end
end

class Cron
  include Sidekiq::Job
  def perform = DONE << "cron"
end

def check(name, want)
  got = yield
  ok = want === got
  puts "#{ok ? "ok  " : "FAIL"} #{name}: #{got.inspect[0, 150]}"
  FAILED << name unless ok
rescue => e
  puts "FAIL #{name}: #{e.class}: #{e.message[0, 200]}"
  FAILED << name
end

def take(count, seconds) = Array.new(count) { DONE.pop(timeout: seconds) }.compact

def wait_for(seconds = 10)
  (seconds * 10).times { (value = yield) ? (return value) : sleep(0.1) }
  nil
end

quiet = Logger.new(File::NULL)
Sidekiq.configure_client { |c| c.redis = { url: URL, db: 1 }; c.logger = quiet }
Redis.new(url: URL).flushall
Sidekiq::Cron.configuration.cron_poll_interval = 1
sidekiq = Sidekiq.configure_embed do |c|
  c.redis = { url: URL, db: 1 }
  c.logger = quiet
  c.concurrency = 5
  c.queues = %w[default geo]
  c[:queues] = %w[default geo] # limit_fetch reads this one
  c[:poll_interval_average] = 1
end
sidekiq.run
Sidekiq::Queue["geo"].limit = 2

numbers = (1..500).to_a
check("500 jobs, each one time", numbers) { Job.perform_bulk(numbers.map { |i| [i] }); take(500, 10).sort }
check("no other run", 0) { DONE.size }
check("limit_fetch, 20 jobs, 2 at a time", [20, 2]) { 20.times { |i| Limited.perform_async(i) }; [take(20, 10).size, $most] }
check("job in 1 s", ["later"]) { Job.perform_in(1, "later"); take(1, 25) }
check("cron", ["cron"]) { Sidekiq::Cron::Job.create(name: "c", cron: "* * * * * *", class: "Cron"); take(1, 25) }
Sidekiq::Cron::Job.destroy_all!

large = SecureRandom.hex(3000)
check("a 6 KB job that fails goes to the retry set", [large]) do
  Bad.perform_async(large)
  wait_for { Sidekiq::RetrySet.new.size == 1 }
  Sidekiq::RetrySet.new.flat_map(&:args)
end
check("it is tried again", 1) do
  Sidekiq::RetrySet.new.first.reschedule(Time.now.to_f)
  wait_for(20) { (job = Sidekiq::RetrySet.new.first) && job["retry_count"].to_i >= 1 && job["retry_count"] }
end
check("reschedule of a 6 KB job from 1000 s to 5000 s", 4950..5050) do
  Job.perform_in(1000, large)
  Sidekiq::ScheduledSet.new.first.reschedule(Time.now.to_f + 5000)
  Sidekiq::ScheduledSet.new.first.score - Time.now.to_f
end
check("one scheduled job", 1) { Sidekiq::ScheduledSet.new.size }
check("metrics, after the heartbeat of 10 s", true) do
  wait_for(25) { (%w[Bad Job Limited] - Sidekiq::Metrics::Query.new.top_jobs(minutes: 5).job_results.keys).empty? }
end
check("statistics", 500..) { Sidekiq::Stats.new.processed }

redis = Redis.new(url: URL)
binary = ([0, 255, 128, 10, 13].pack("C*") * 300)
check("cache: binary value", binary) { redis.set("c", binary, px: 60_000); redis.get("c").b }
check("cache: INCRBY, EXPIRE NX, TTL", [1, 1, 60]) { redis.pipelined { |p| p.incrby("n", 1); p.call(:expire, "n", 60, "NX") } + [redis.ttl("n")] }
check("cache: SCAN", 50) { 50.times { |i| redis.set("v:#{i}", 1) }; redis.scan_each(match: "v:*", count: 1000).to_a.uniq.size }
check("ActionCable: second SUBSCRIBE and a message", ["hi"]) do
  got = []
  thread = Thread.new do
    cable = Redis.new(url: URL)
    cable.subscribe("internal") do |on|
      on.subscribe { |channel, _| cable.subscribe("room") if channel == "internal" }
      on.message { |_, message| got << message; cable.unsubscribe }
    end
  end
  wait_for { redis.publish("room", "hi") == 1 }
  thread.join(3)
  got
end
sidekiq.stop
puts FAILED.empty? ? "PASS: Sidekiq #{Sidekiq::VERSION}" : "FAILED: #{FAILED.join("; ")}"
exit!(FAILED.empty?)
