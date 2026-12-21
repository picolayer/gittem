---
type: added
scope: contracts
---
HTTP routes are read in Java, Kotlin, Ruby and PHP: Spring controllers, ktor's routing blocks, Rails' `config/routes.rb` (with `namespace`, `scope` and `resources`), Sinatra, and Laravel's `Route::` calls under `prefix` groups. On spring-petclinic 17 routes are found where there were none, on mastodon 778 and on koel 238. Routes in benchmark code and `testData` fixtures are no longer read as served, and a Java app whose package path holds `samples` no longer loses its routes.
