---
type: fixed
scope: gui
---
A job that prints thousands of lines a second no longer freezes its page: output is drawn once per frame, only new lines render, and only a job whose page is open keeps its output in the browser. Lines the page missed are read again.
