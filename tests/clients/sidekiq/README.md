# Sidekiq 8.1.7 test

```bash
gem install sidekiq:8.1.7 sidekiq-cron:2.4.0 sidekiq-limit_fetch:4.4.1 redis:4.8.1
ruby kiq.rb 6379
```

It checks jobs, limit_fetch, cron, a 6 KB job that fails and is tried again, reschedule, metrics,
and the commands of the Rails cache store and ActionCable. The exit status is 1 if a value is wrong.
The program deletes all data of the server.
