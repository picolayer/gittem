---
type: fixed
scope: wait
---
A wait or watch that outlives a hub restart now hears what happened while the hub was down: checks that finished on its pull request, a review, a merge, a run that ended or the base branch moving. Before, the restarted hub took what it found as the starting point and said nothing.
