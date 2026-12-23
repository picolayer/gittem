---
type: added
scope: code
---
`gm index --services` reads lambdas from where they're declared: `serverless.yml`, SAM and CloudFormation templates, CDK stacks in TypeScript and Python, and Terraform. A lambda keeps the names it's declared under (construct ids, function names), and one whose handler the code alone doesn't give away is found too. `deployables` under `[topology]` in `gittem.toml` adds deployables none of these describe.
