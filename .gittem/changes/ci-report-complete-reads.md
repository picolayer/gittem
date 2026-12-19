---
type: fixed
scope: ci
---
`gm ci report` and `gm ci escapes` read every run in the period: a day with more runs than GitHub lists for one query (1,000) is read in smaller windows. When even a quarter of an hour has more, the headline says the result is partial, with how many runs were read of how many GitHub counted. `gm ci escapes` reads only the default branch's push runs, and each suspect's runs from its branch, so a busy day of pull request runs no longer hides pushes. A PR none of whose runs were found shows its wait and run count as unknown instead of 0, and the medians leave it out. The same goes for the CI page in the GUI.
