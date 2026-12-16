/** Sample data for importing CI/CD from Jenkins, GitHub Actions and GitLab CI. */

export type CiSource = "Jenkins" | "GitHub Actions" | "GitLab CI"
export const CI_SOURCES = [
  "Jenkins",
  "GitHub Actions",
  "GitLab CI",
] as const satisfies readonly CiSource[]

/** native = runs as-is, adapted = mapped to a gittem concept, attention = needs a human decision. */
export type Compat = "native" | "adapted" | "attention"

export interface CompatRow {
  source: string
  target: string
  compat: Compat
  note: string
}

export interface DetectedPipeline {
  name: string
  file: string
  jobs: number
  triggers: string
  runs30d: number
  native: number
  adapted: number
  attention: number
}

export interface ParityStep {
  step: string
  oldMs: number
  newMs: number
  exit: [number, number]
  outputs: "identical" | "equivalent" | "differs"
  artifact?: string
}

export interface CiImport {
  source: CiSource
  found: string
  concepts: string[]
  pipelines: DetectedPipeline[]
  original: { file: string; code: string }
  mapped: string
  compat: CompatRow[]
  parity: { run: string; old: string; steps: ParityStep[] }
}

export const CI_IMPORTS: Record<CiSource, CiImport> = {
  Jenkins: {
    source: "Jenkins",
    found:
      "jenkins.acme.internal · 14 jobs · 3 shared libraries · 6 agent labels",
    concepts: [
      "Declarative + scripted Jenkinsfiles",
      "Shared libraries (@Library)",
      "Agents & labels",
      "withCredentials bindings",
      "stash / unstash",
      "parallel stages",
      "post { always / failure }",
    ],
    pipelines: [
      {
        name: "api / main",
        file: "acme/api/Jenkinsfile",
        jobs: 12,
        triggers: "push, PR, nightly",
        runs30d: 412,
        native: 8,
        adapted: 3,
        attention: 1,
      },
      {
        name: "firmware / release",
        file: "acme/robot-fw/Jenkinsfile (scripted)",
        jobs: 9,
        triggers: "tag v*",
        runs30d: 22,
        native: 4,
        adapted: 4,
        attention: 1,
      },
      {
        name: "admin / main",
        file: "acme/admin/Jenkinsfile",
        jobs: 6,
        triggers: "push, PR",
        runs30d: 288,
        native: 6,
        adapted: 0,
        attention: 0,
      },
      {
        name: "nightly-e2e",
        file: "ci/jobs/nightly-e2e.groovy",
        jobs: 4,
        triggers: "cron H 2 * * *",
        runs30d: 30,
        native: 2,
        adapted: 1,
        attention: 1,
      },
    ],
    original: {
      file: "acme/api/Jenkinsfile",
      code: `@Library('acme-ci@v3') _

pipeline {
  agent { label 'linux && docker' }
  environment {
    CARGO_HOME = "\${WORKSPACE}/.cargo"
  }
  stages {
    stage('Build') {
      steps {
        sh 'cargo build --release --locked'
        stash name: 'bin', includes: 'target/release/api'
      }
    }
    stage('Test') {
      parallel {
        stage('unit') { steps { sh 'cargo test --lib' } }
        stage('integration') {
          agent { label 'linux && postgres' }
          steps {
            withCredentials([string(credentialsId: 'stripe-test', variable: 'STRIPE_KEY')]) {
              sh 'cargo test --test integration'
            }
          }
        }
      }
    }
    stage('Package') {
      steps {
        unstash 'bin'
        acmeDockerPush(image: 'acme/api')   // shared library step
      }
    }
  }
  post { failure { slackSend channel: '#ci', message: "api failed" } }
}`,
    },
    mapped: `# .gittem/env.yaml (generated from Jenkinsfile, 1 item to review)
toolchain:
  rust: 1.88            # from rust-toolchain.toml
services:
  postgres: { image: postgres:17 }   # label 'postgres'

jobs:
  build:
    run: cargo build --release --locked
    needs: [linux, docker]           # agent label 'linux && docker'
    artifacts: [target/release/api]  # stash 'bin'
  unit:
    run: cargo test --lib
    after: [build]
  integration:
    run: cargo test --test integration
    after: [build]
    services: [postgres]
    secrets: [STRIPE_KEY]            # withCredentials 'stripe-test'
  package:
    after: [unit, integration]
    uses: artifacts.build            # unstash 'bin'
    run: ./ci/docker-push.sh acme/api   # TODO acmeDockerPush (shared lib)

notify:
  on_failure: slack:#ci`,
    compat: [
      {
        source: "sh 'cargo build …'",
        target: "job.run",
        compat: "native",
        note: "Shell steps run unchanged on a matching node.",
      },
      {
        source: "agent { label 'linux && docker' }",
        target: "job.needs: [linux, docker]",
        compat: "native",
        note: "Labels map to node capabilities in the fabric.",
      },
      {
        source: "parallel { … }",
        target: "jobs with the same after:",
        compat: "native",
        note: "Parallelism comes from the job graph.",
      },
      {
        source: "stash / unstash",
        target: "gittem artifacts",
        compat: "adapted",
        note: "Content-addressed; shared across nodes and cached by hash.",
      },
      {
        source: "withCredentials([string …])",
        target: "secrets: [STRIPE_KEY]",
        compat: "adapted",
        note: "Credential 'stripe-test' imported to Secrets & Env, synced from Jenkins.",
      },
      {
        source: "post { failure { slackSend } }",
        target: "notify.on_failure",
        compat: "adapted",
        note: "Through the Slack integration.",
      },
      {
        source: "acmeDockerPush (@Library acme-ci)",
        target: "script or reusable job",
        compat: "attention",
        note: "Groovy shared library step. Agent proposes ci/docker-push.sh from its source.",
      },
    ],
    parity: {
      run: "api / main @ 7e21c04",
      old: "Jenkins build #4127",
      steps: [
        {
          step: "checkout",
          oldMs: 8200,
          newMs: 900,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "build",
          oldMs: 312000,
          newMs: 96000,
          exit: [0, 0],
          outputs: "identical",
          artifact: "api · sha256:9f3c…a1e2",
        },
        {
          step: "unit",
          oldMs: 74000,
          newMs: 38000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "integration",
          oldMs: 188000,
          newMs: 121000,
          exit: [0, 0],
          outputs: "equivalent",
        },
        {
          step: "package",
          oldMs: 61000,
          newMs: 44000,
          exit: [0, 0],
          outputs: "identical",
          artifact: "acme/api:7e21c04 · sha256:51bd…07c3",
        },
        {
          step: "notify",
          oldMs: 1200,
          newMs: 300,
          exit: [0, 0],
          outputs: "identical",
        },
      ],
    },
  },
  "GitHub Actions": {
    source: "GitHub Actions",
    found:
      "acme · 5 repos · 11 workflows · 2 reusable workflows · 3 composite actions",
    concepts: [
      "Workflows & triggers",
      "Reusable workflows (workflow_call)",
      "Composite actions",
      "strategy.matrix",
      "runs-on (hosted + self-hosted)",
      "secrets & environments",
      "actions/cache",
    ],
    pipelines: [
      {
        name: "ci.yml",
        file: "acme/api/.github/workflows/ci.yml",
        jobs: 7,
        triggers: "push, pull_request",
        runs30d: 903,
        native: 9,
        adapted: 4,
        attention: 0,
      },
      {
        name: "release.yml",
        file: "acme/api/.github/workflows/release.yml",
        jobs: 4,
        triggers: "tag v*",
        runs30d: 18,
        native: 3,
        adapted: 2,
        attention: 1,
      },
      {
        name: "e2e.yml (reusable)",
        file: "acme/.github/.github/workflows/e2e.yml",
        jobs: 2,
        triggers: "workflow_call",
        runs30d: 640,
        native: 2,
        adapted: 2,
        attention: 0,
      },
      {
        name: "admin-ci.yml",
        file: "acme/admin/.github/workflows/ci.yml",
        jobs: 5,
        triggers: "push, pull_request",
        runs30d: 515,
        native: 5,
        adapted: 1,
        attention: 0,
      },
    ],
    original: {
      file: "acme/api/.github/workflows/ci.yml",
      code: `name: ci
on: [push, pull_request]

jobs:
  test:
    runs-on: \${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-24.04, macos-15]
        node: [20, 22]
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with: { node-version: \${{ matrix.node }} }
      - uses: actions/cache@v4
        with:
          path: ~/.pnpm-store
          key: pnpm-\${{ hashFiles('pnpm-lock.yaml') }}
      - uses: ./.github/actions/install   # composite action
      - run: pnpm test
        env:
          DATABASE_URL: \${{ secrets.TEST_DATABASE_URL }}

  e2e:
    needs: test
    uses: acme/.github/.github/workflows/e2e.yml@main
    secrets: inherit`,
    },
    mapped: `# .gittem/env.yaml (generated from ci.yml, nothing to review)
toolchain:
  node: [20, 22]       # actions/setup-node@v4 + matrix.node
  pnpm: 9              # from packageManager

jobs:
  test:
    matrix:
      os: [linux, macos]   # ubuntu-24.04 / macos-15 → node capability
      node: [20, 22]
    run:
      - ./.github/actions/install/run.sh   # composite action, inlined
      - pnpm test
    secrets: [TEST_DATABASE_URL]
    # actions/cache → automatic, keyed by pnpm-lock.yaml hash

  e2e:
    after: [test]
    include: acme/.github:e2e   # reusable workflow → shared job
    secrets: inherit`,
    compat: [
      {
        source: "actions/checkout@v4",
        target: "built in",
        compat: "native",
        note: "Workspaces are already checked out at the commit.",
      },
      {
        source: "actions/setup-node@v4",
        target: "toolchain.node in env.yaml",
        compat: "adapted",
        note: "Pinned toolchains, installed once per node and cached.",
      },
      {
        source: "actions/cache@v4",
        target: "automatic content cache",
        compat: "adapted",
        note: "Keys are derived from lockfiles; no cache steps needed.",
      },
      {
        source: "strategy.matrix (os × node)",
        target: "job.matrix",
        compat: "native",
        note: "4 combinations; macos runs on mac-mini.",
      },
      {
        source: "runs-on: ubuntu-24.04 / macos-15",
        target: "node capabilities",
        compat: "native",
        note: "Self-hosted labels map 1:1.",
      },
      {
        source: "uses: ./.github/actions/install",
        target: "inlined script",
        compat: "adapted",
        note: "Composite action steps are inlined; source stays in place.",
      },
      {
        source: "uses: …/e2e.yml@main (workflow_call)",
        target: "include: shared job",
        compat: "adapted",
        note: "Reusable workflows become shared jobs across repos.",
      },
      {
        source: "secrets.TEST_DATABASE_URL",
        target: "secrets: [TEST_DATABASE_URL]",
        compat: "native",
        note: "Names kept; values synced from GitHub environments.",
      },
    ],
    parity: {
      run: "ci.yml @ 7e21c04",
      old: "GitHub run 11823041",
      steps: [
        {
          step: "test (linux, 20)",
          oldMs: 142000,
          newMs: 41000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "test (linux, 22)",
          oldMs: 139000,
          newMs: 39000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "test (macos, 20)",
          oldMs: 233000,
          newMs: 88000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "test (macos, 22)",
          oldMs: 229000,
          newMs: 86000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "e2e / playwright",
          oldMs: 318000,
          newMs: 112000,
          exit: [0, 0],
          outputs: "equivalent",
          artifact: "report.zip · sha256:c0de…44f1",
        },
      ],
    },
  },
  "GitLab CI": {
    source: "GitLab CI",
    found: "gitlab.acme.dev · 3 projects · 4 includes · 5 runner tags",
    concepts: [
      ".gitlab-ci.yml stages",
      "needs (DAG)",
      "include: local / project / template",
      "rules & only/except",
      "runners & tags",
      "artifacts & cache",
      "services",
    ],
    pipelines: [
      {
        name: "data-pipeline",
        file: "acme/data/.gitlab-ci.yml",
        jobs: 10,
        triggers: "push, MR, schedule",
        runs30d: 377,
        native: 7,
        adapted: 4,
        attention: 1,
      },
      {
        name: "infra",
        file: "acme/infra/.gitlab-ci.yml",
        jobs: 6,
        triggers: "MR, manual",
        runs30d: 96,
        native: 4,
        adapted: 1,
        attention: 1,
      },
      {
        name: "docs",
        file: "acme/docs/.gitlab-ci.yml",
        jobs: 3,
        triggers: "push",
        runs30d: 120,
        native: 3,
        adapted: 0,
        attention: 0,
      },
    ],
    original: {
      file: "acme/data/.gitlab-ci.yml",
      code: `include:
  - project: acme/ci-templates
    file: /python.yml

stages: [lint, test, build]

lint:
  stage: lint
  extends: .python
  script: ruff check .

test:
  stage: test
  tags: [docker, gpu]
  services:
    - name: postgres:17
      alias: db
  variables:
    DATABASE_URL: postgres://db/test
  script: pytest -q
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
    - changes: [src/**/*, tests/**/*]

build:
  stage: build
  needs: [test]
  script: python -m build
  artifacts:
    paths: [dist/]
    expire_in: 1 week
  only: [main]`,
    },
    mapped: `# .gittem/env.yaml (generated from .gitlab-ci.yml, 1 item to review)
toolchain:
  python: "3.13"     # from .python template (acme/ci-templates)
  uv: latest
services:
  db: { image: postgres:17 }      # services: postgres → dev service

jobs:
  lint:
    run: ruff check .
  test:
    after: [lint]                # stage order
    needs: [docker, gpu]         # runner tags
    services: [db]
    env: { DATABASE_URL: postgres://db/test }
    run: pytest -q
    when: { intent: true, changed: [src/**, tests/**] }   # rules
  build:
    after: [test]
    run: python -m build
    artifacts: { paths: [dist/], keep: 7d }
    when: { branch: main }       # only: [main]`,
    compat: [
      {
        source: "stages: [lint, test, build]",
        target: "job graph (after:)",
        compat: "native",
        note: "Stage order becomes edges; independent jobs run in parallel.",
      },
      {
        source: "needs: [test]",
        target: "after: [test]",
        compat: "native",
        note: "DAG kept as-is.",
      },
      {
        source: "include: project acme/ci-templates",
        target: "toolchain + shared job",
        compat: "adapted",
        note: "Template .python resolved and inlined; source tracked.",
      },
      {
        source: "rules: if / changes",
        target: "when: { intent, changed }",
        compat: "adapted",
        note: "MR events map to intents; changes use the code graph (affected only).",
      },
      {
        source: "tags: [docker, gpu]",
        target: "node capabilities",
        compat: "native",
        note: "gpu → cloud-1 (L4).",
      },
      {
        source: "services: postgres",
        target: "dev service (db)",
        compat: "adapted",
        note: "Same image; also usable in local dev with gittem up.",
      },
      {
        source: "artifacts: expire_in 1 week",
        target: "artifacts.keep: 7d",
        compat: "native",
        note: "Stored content-addressed.",
      },
      {
        source: "only: [main]",
        target: "when.branch",
        compat: "attention",
        note: "Deprecated only/except: confirm the MR pipeline should skip build.",
      },
    ],
    parity: {
      run: "data-pipeline @ 3b91f20",
      old: "GitLab pipeline 88412",
      steps: [
        {
          step: "lint",
          oldMs: 21000,
          newMs: 6000,
          exit: [0, 0],
          outputs: "identical",
        },
        {
          step: "test",
          oldMs: 402000,
          newMs: 230000,
          exit: [0, 0],
          outputs: "equivalent",
        },
        {
          step: "build",
          oldMs: 58000,
          newMs: 31000,
          exit: [0, 0],
          outputs: "identical",
          artifact: "dist/acme_data-1.8.0.whl · sha256:7a2e…9b10",
        },
      ],
    },
  },
}

export const CUTOVER = [
  {
    stage: "Shadow mode",
    detail:
      "gittem runs every pipeline next to the old CI, results are compared but not reported.",
    state: "active",
    meta: "day 4 of 7 · 412 runs · 100% parity",
  },
  {
    stage: "Dual run",
    detail:
      "Both systems report checks; gittem is required, the old CI is advisory.",
    state: "next",
    meta: "needs 7 days at ≥ 99% parity",
  },
  {
    stage: "Switch",
    detail:
      "Old CI stops reporting. Webhooks, badges and branch protection point at gittem.",
    state: "later",
    meta: "one click, reversible for 14 days",
  },
  {
    stage: "Decommission",
    detail:
      "Export old run history to the event log, archive Jenkinsfiles, release agents.",
    state: "later",
    meta: "frees 6 Jenkins agents",
  },
] as const
