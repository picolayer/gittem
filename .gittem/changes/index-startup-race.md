---
type: fixed
scope: code
---
An edit made while the hub was starting could stay out of the index until the file changed again. The watcher set up its projects one after another, so a checkout could be edited before it was watched. The hub now reindexes a checkout once its watch begins if the index was built before. Two builds of one project also ran at once, the startup build and one the watcher began, and the older could replace the newer; builds of a project now run one at a time. A save that the watcher reports again after it was indexed no longer causes a second reindex.
