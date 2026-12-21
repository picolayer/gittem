---
type: fixed
scope: conflicts
---
Removing a Java or Kotlin definition is noticed in more of the ways they're written: after annotations on the same line (`@Override public int size() {`), generic methods with a visibility (`public <T> T read(…) {`), interface methods without a body, annotation types, `static final` fields of any name, and Kotlin's top-level properties with modifiers or a receiver. On the bench repositories, removals detected went from 90% to 98% on gson and from 81% to 91% on guava.
