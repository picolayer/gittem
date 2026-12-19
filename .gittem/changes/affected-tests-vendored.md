---
type: fixed
scope: test
---
Changes to vendored and built files (build folders, `.xcframework` bundles, Carthage and CocoaPods checkouts, files marked `linguist-vendored` or `linguist-generated` in `.gitattributes`) are no longer reported as unindexed code that needs its own test suite. Name your own with the `test.vendored` project setting.
