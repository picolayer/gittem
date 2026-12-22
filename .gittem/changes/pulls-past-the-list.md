---
type: fixed
scope: watches
---
On a repository with more than 100 open pull requests, the hub no longer asks GitHub about the others one by one every 10 seconds, which could take 3,600 of an hour's 5,000 GraphQL requests. It asks for all of them in one request, every five minutes, and every 30 seconds for one you watch.
