---
type: added
scope: secrets
---
Decide when an agent may use a secret: name it under `agents.approve` in `.gittem/secrets.yaml`, and the agent asks with `gm run --ask`. You allow or refuse it from any page of the GUI, or with `gm secrets approve`.
