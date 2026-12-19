---
type: fixed
scope: design
---
`gm design` and the `design_system` tool read the tokens of a theme kept in code, such as an MUI `createTheme` module and the palette modules beside it, with their light and dark values, and count a `components/core` folder of wrappers as the app's primitives. When an app's library keeps its theme in code and none of it can be read, it says "unsupported design system" instead of reporting 0 tokens. `design:` in `.gittem/project.yaml` names the primitives folder and theme modules when they live elsewhere.
