
### B3

**sealed half** (51 tasks: Python 15, Go 10, Rust 12, TS/JS 14)

Each cell: recall@10 / MRR over the tasks the arm answered; the last column counts tasks with an error or a timeout (scored 0).

| Arm | Python | Go | Rust | TS/JS | All: recall@5 | All: recall@10 | All: MRR | errors / timeouts |
|---|---|---|---|---|---|---|---|---|
| plain | 0.27 / 0.06 (15) | 0.13 / 0.07 (10) | 0.17 / 0.11 (12) | 0.07 / 0.02 (14) | 0.06 | 0.16 | 0.06 | 0 / 0 |
| gittem | 1.00 / 0.69 (15) | 0.70 / 0.47 (10) | 0.75 / 0.53 (12) | 0.43 / 0.29 (14) | 0.66 | 0.73 | 0.50 | 0 / 0 |
| gittem+ids | 0.33 / 0.22 (15) | 0.03 / 0.12 (10) | 0.25 / 0.13 (12) | 0.14 / 0.08 (14) | 0.20 | 0.20 | 0.14 | 0 / 0 |
| sgx | 0.67 / 0.50 (15) | 0.17 / 0.16 (10) | 0.33 / 0.18 (12) | 0.36 / 0.06 (14) | 0.30 | 0.41 | 0.24 | 0 / 0 |
| codegraph | 0.73 / 0.41 (15) | 0.33 / 0.31 (10) | 0.33 / 0.20 (12) | 0.14 / 0.11 (14) | 0.34 | 0.40 | 0.26 | 0 / 0 |
| cbm | 0.73 / 0.33 (15) | 0.37 / 0.22 (10) | 0.75 / 0.42 (12) | 0.32 / 0.15 (14) | 0.45 | 0.55 | 0.28 | 0 / 0 |
| graphify | 0.60 / 0.28 (15) | 0.73 / 0.20 (10) | 0.29 / 0.11 (12) | 0.30 / 0.17 (14) | 0.28 | 0.47 | 0.19 | 0 / 0 |
| gitnexus | 0.40 / 0.07 (15) | 0.40 / 0.11 (10) | 0.25 / 0.07 (12) | 0.23 / 0.12 (14) | 0.18 | 0.32 | 0.09 | 0 / 0 |
| repowise | 0.60 / 0.49 (15) | 0.17 / 0.07 (10) | 0.38 / 0.09 (12) | 0.29 / 0.13 (14) | 0.23 | 0.38 | 0.22 | 0 / 0 |
| gortex | 0.53 / 0.41 (15) | 0.00 / 0.00 (10) | 0.00 / 0.00 (12) | 0.00 / 0.00 (14) | 0.16 | 0.16 | 0.12 | 0 / 0 |
| gortex+explore | 0.67 / 0.44 (15) | 0.43 / 0.21 (10) | 0.38 / 0.42 (12) | 0.14 / 0.03 (14) | 0.33 | 0.41 | 0.28 | 0 / 0 |
| serena | 0.40 / 0.15 (15) | 0.03 / 0.11 (10) | 0.12 / 0.07 (12) | 0.07 / 0.04 (14) | 0.12 | 0.17 | 0.09 | 2 / 2 |

Sealed half, recall@10 per repository (tasks in brackets):

| Arm | scikit-learn (5) | matplotlib (5) | astropy (5) | prometheus (4) | hugo (3) | terraform (3) | ruff (4) | tokio (5) | nushell (3) | babel (3) | vue-core (3) | docusaurus (3) | preact (5) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| plain | 0.60 | 0.20 | 0.00 | 0.33 | 0.00 | 0.00 | 0.00 | 0.20 | 0.33 | 0.00 | 0.33 | 0.00 | 0.00 |
| gittem | 1.00 | 1.00 | 1.00 | 0.92 | 0.33 | 0.78 | 1.00 | 1.00 | 0.00 | 0.33 | 0.33 | 0.33 | 0.60 |
| gittem+ids | 0.60 | 0.00 | 0.40 | 0.08 | 0.00 | 0.00 | 0.50 | 0.20 | 0.00 | 0.00 | 0.00 | 0.33 | 0.20 |
| sgx | 0.80 | 0.60 | 0.60 | 0.42 | 0.00 | 0.00 | 0.25 | 0.60 | 0.00 | 0.00 | 0.33 | 0.00 | 0.80 |
| codegraph | 1.00 | 0.60 | 0.60 | 0.75 | 0.00 | 0.11 | 0.00 | 0.80 | 0.00 | 0.00 | 0.00 | 0.33 | 0.20 |
| cbm | 1.00 | 0.60 | 0.60 | 0.92 | 0.00 | 0.00 | 1.00 | 0.60 | 0.67 | 0.00 | 0.17 | 0.00 | 0.80 |
| graphify | 0.60 | 0.80 | 0.40 | 0.58 | 1.00 | 0.67 | 0.50 | 0.30 | 0.00 | 0.00 | 0.75 | 0.33 | 0.20 |
| gitnexus | 0.40 | 0.20 | 0.60 | 0.25 | 0.67 | 0.33 | 0.50 | 0.20 | 0.00 | 0.00 | 0.08 | 0.33 | 0.40 |
| repowise | 0.80 | 0.60 | 0.40 | 0.42 | 0.00 | 0.00 | 0.25 | 0.50 | 0.33 | 0.00 | 0.67 | 0.33 | 0.20 |
| gortex | 0.80 | 0.60 | 0.20 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| gortex+explore | 0.80 | 0.40 | 0.80 | 0.58 | 0.33 | 0.33 | 0.75 | 0.30 | 0.00 | 0.00 | 0.00 | 0.33 | 0.20 |
| serena | 0.40 | 0.40 | 0.40 | 0.08 | 0.00 | 0.00 | 0.00 | 0.30 | 0.00 | 0.00 | 0.00 | 0.00 | 0.20 |

**dev half** (44 tasks: Python 15, Go 9, Rust 9, TS/JS 11)

Each cell: recall@10 / MRR over the tasks the arm answered; the last column counts tasks with an error or a timeout (scored 0).

| Arm | Python | Go | Rust | TS/JS | All: recall@5 | All: recall@10 | All: MRR | errors / timeouts |
|---|---|---|---|---|---|---|---|---|
| plain | 0.59 / 0.24 (15) | 0.33 / 0.10 (9) | 0.33 / 0.11 (9) | 0.00 / 0.02 (11) | 0.18 | 0.34 | 0.13 | 0 / 0 |
| gittem | 0.94 / 0.79 (15) | 0.78 / 0.56 (9) | 0.78 / 0.64 (9) | 0.59 / 0.43 (11) | 0.69 | 0.79 | 0.62 | 0 / 0 |
| gittem+ids | 0.37 / 0.38 (15) | 0.24 / 0.27 (9) | 0.22 / 0.22 (9) | 0.14 / 0.12 (11) | 0.25 | 0.25 | 0.26 | 0 / 0 |

### B1 overview

B1 overview. The first three columns cover the 13 B3 repositories: median full index time, the largest peak memory, and median save-to-fresh-answer (gittem: in brackets, with a hub that has finished starting). Then the full index time on each B1-only repository. *timeout* is no index within the limit.

| Arm | Index, median (s) | Peak memory, max (MiB) | Freshness, median (s) | kubernetes index (s) | vscode index (s) | home-assistant index (s) | roslyn index (s) |
|---|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.02 | 0.0 | 0.0 | 0.0 | 0.0 |
| gittem | 0.3 | 135 | 0.57, not reflected on 5 of 13 (0.32, 11 repos) | 3.5 | 8.6 | 4.6 | 10.0 |
| sgx | 5.7 | 2645 | 1.19 | 250.2 | 210.2 | 173.2 | 437.9 |
| codegraph | 7.8 | 2420 | 2.00 | 143.2 | 516.0 | 160.3 | 482.9 |
| cbm | 5.1 | 1990 | 6.09 | 103.5 | 182.9 | 70.2 | 179.6 |
| graphify | 12.8 | 814 | 12.36 | 898.8 | 468.8 | 405.5 | 421.4 |
| gitnexus | 90.5 | 3400 | 37.28 | failed | timeout | failed | failed |
| repowise | 94.7 | 1085 | 38.65 | timeout | timeout | timeout | timeout |
| gortex | 23.9 | 2700 | 0.45 | timeout | timeout | timeout | timeout |
| serena | 17.2 | 1800 | 6.82 | timeout | 29.1 | 399.1 | failed |

### B1 per repository

**scikit-learn** @ e886ce4e1444

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.02 | command (update 0.00s, then query) |
| gittem | 0.3 (warm cache: 0.06) | 89 | 3.4 | yes | not reflected | watcher |
| sgx | 5.7 | 527 | 81.4 | yes | 1.34 | command (update 1.06s, then query) |
| codegraph | 9.5 | 1391 | 86.4 | yes | 2.00 | command (update 1.89s, then query) |
| cbm | 5.1 | 412 | 123.1 | yes | 5.87 | command (update 5.06s, then query) |
| graphify | 14.5 | 328 | 65.4 | yes | 9.92 | command (update 9.61s, then query) |
| gitnexus | 90.5 | 1724 | 207.4 | yes | 33.56 | command (update 33.07s, then query) |
| repowise | 94.7 | 855 | 242.3 | yes | 38.83 | command (update 37.70s, then query) |
| gortex | 22.2 | 1885 | 429.1 | yes | 0.58 | watcher |
| serena | 9.0 | 378 | 53.6 | yes | 6.30 | command (update 2.86s, then query) |

**matplotlib** @ 66ba515e6716

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.02 | command (update 0.00s, then query) |
| gittem | 0.3 (warm cache: 0.07) | 95 | 2.8 | yes | 1.03 | watcher |
| sgx | 4.5 | 480 | 59.5 | yes | 1.19 | command (update 0.91s, then query) |
| codegraph | 13.9 | 1377 | 75.5 | yes | 3.47 | command (update 3.36s, then query) |
| cbm | 5.9 | 451 | 141.3 | yes | 6.84 | command (update 6.05s, then query) |
| graphify | 15.7 | 357 | 70.2 | yes | 12.98 | command (update 12.62s, then query) |
| gitnexus | 98.9 | 1696 | 220.5 | yes | 38.04 | command (update 37.48s, then query) |
| repowise | 117.8 | 1039 | 269.1 | yes | 39.52 | command (update 38.28s, then query) |
| gortex | 20.5 | 2080 | 453.7 | yes | 0.52 | watcher |
| serena | 6.6 | 326 | 39.4 | yes | 6.21 | command (update 2.99s, then query) |

**astropy** @ 80c3854a5f4f

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.01 | command (update 0.00s, then query) |
| gittem | 0.4 (warm cache: 0.09) | 110 | 4.5 | yes | not reflected (settled hub: 0.34) | watcher |
| sgx | 6.2 | 528 | 92.1 | yes | 1.78 | command (update 0.86s, then query) |
| codegraph | 10.4 | 1674 | 92.9 | yes | 2.54 | command (update 2.44s, then query) |
| cbm | 7.5 | 506 | 166.0 | yes | 8.36 | command (update 7.56s, then query) |
| graphify | 18.5 | 403 | 86.9 | yes | 13.58 | command (update 13.19s, then query) |
| gitnexus | 113.9 | 1859 | 277.9 | yes | 37.28 | command (update 36.82s, then query) |
| repowise | 123.7 | 984 | 323.6 | yes | 38.65 | command (update 37.51s, then query) |
| gortex | 23.9 | 2270 | 520.5 | yes | 0.45 | watcher |
| serena | 8.1 | 454 | 54.4 | yes | 7.14 | command (update 3.28s, then query) |

**terraform** @ 047c1af0b4a9

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.03 | command (update 0.00s, then query) |
| gittem | 0.4 (warm cache: 0.12) | 101 | 4.6 | yes | not reflected (settled hub: 0.32) | watcher |
| sgx | 12.3 | 551 | 133.6 | yes | 1.12 | command (update 0.76s, then query) |
| codegraph | 8.8 | 1291 | 126.0 | yes | 3.21 | command (update 3.10s, then query) |
| cbm | 7.0 | 552 | 199.0 | yes | 7.32 | command (update 6.55s, then query) |
| graphify | 17.4 | 646 | 126.3 | yes | 22.08 | command (update 21.39s, then query) |
| gitnexus | 126.7 | 3400 | 284.5 | yes | 66.77 | command (update 66.25s, then query) |
| repowise | 162.1 | 1085 | 407.0 | yes | 44.70 | command (update 43.37s, then query) |
| gortex | 84.3 | 2700 | 1384.4 | yes | 0.42 | watcher |
| serena | 116.0 | 1203 | 41.0 | yes | 12.43 | command (update 6.12s, then query) |

**ruff** @ 13a6b5600b47

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.02 | command (update 0.00s, then query) |
| gittem | 0.4 (warm cache: 0.15) | 135 | 5.7 | yes | 1.06 (settled hub: 0.42) | watcher |
| sgx | 10.4 | 577 | 147.4 | NO | 3.01 | command (update 2.25s, then query) |
| codegraph | 12.5 | 1725 | 147.9 | yes | 2.86 | command (update 2.75s, then query) |
| cbm | 6.7 | 578 | 204.5 | yes | 8.07 | command (update 7.30s, then query) |
| graphify | 24.0 | 499 | 106.9 | yes | 20.41 | command (update 19.88s, then query) |
| gitnexus | 198.1 | 3115 | 228.9 | yes | 152.60 | command (update 152.02s, then query) |
| repowise | 109.3 | 980 | 402.4 | yes | 38.36 | command (update 37.07s, then query) |
| gortex | 53.1 | 2642 | 891.1 | yes | 0.67 | watcher |
| serena | 64.4 | 572 | 42.4 | yes | 8.61 | command (update 4.08s, then query) |

**tokio** @ b8ac94ed70df

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.01 | command (update 0.00s, then query) |
| gittem | 0.2 (warm cache: 0.04) | 57 | 1.7 | yes | not reflected (settled hub: 0.22) | watcher |
| sgx | 2.4 | 381 | 29.9 | yes | 0.91 | command (update 0.73s, then query) |
| codegraph | 4.0 | 583 | 39.1 | yes | 0.97 | command (update 0.87s, then query) |
| cbm | 2.9 | 243 | 56.7 | yes | 3.57 | command (update 2.78s, then query) |
| graphify | 4.7 | 191 | 24.8 | yes | 4.22 | command (update 4.04s, then query) |
| gitnexus | 35.1 | 1294 | 114.9 | yes | 20.42 | command (update 20.07s, then query) |
| repowise | 33.9 | 640 | 125.3 | yes | 20.00 | command (update 18.97s, then query) |
| gortex | 10.2 | 1211 | 197.8 | yes | 0.50 | watcher |
| serena | 7.5 | 316 | 12.2 | yes | 3.71 | command (update 1.80s, then query) |

**nushell** @ fb34a4fc6c9c

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.02 | command (update 0.00s, then query) |
| gittem | 0.4 (warm cache: 0.08) | 100 | 3.7 | yes | 0.72 (settled hub: 0.33) | watcher |
| sgx | 4.6 | 473 | 66.8 | yes | 2.05 | command (update 1.65s, then query) |
| codegraph | 7.8 | 1200 | 88.1 | yes | 1.90 | command (update 1.80s, then query) |
| cbm | 4.4 | 377 | 122.0 | yes | 6.09 | command (update 4.29s, then query) |
| graphify | 11.5 | 323 | 58.6 | yes | 8.87 | command (update 8.57s, then query) |
| gitnexus | 108.7 | 2742 | 162.6 | yes | 83.50 | command (update 82.94s, then query) |
| repowise | 76.0 | 802 | 290.9 | yes | 30.94 | command (update 29.81s, then query) |
| gortex | 28.1 | 1785 | 513.2 | yes | 1.15 | watcher |
| serena | 63.2 | 520 | 23.9 | yes | 8.58 | command (update 3.92s, then query) |

**babel** @ 4e6e3cf1395c

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.08 | command (update 0.00s, then query) |
| gittem | 0.7 (warm cache: 0.35) | 123 | 3.2 | yes | 0.85 (settled hub: 1.24) | watcher |
| sgx | 63.6 | 2645 | 406.7 | yes | 21.69 | command (update 10.59s, then query) |
| codegraph | 36.0 | 2420 | 182.0 | yes | 13.78 | command (update 13.60s, then query) |
| cbm | 18.8 | 1990 | 981.6 | yes | 22.07 | command (update 21.21s, then query) |
| graphify | 77.2 | 814 | 82.0 | yes | 49.47 | command (update 48.93s, then query) |
| gitnexus | 80.3 | 1533 | 221.9 | yes | 40.52 | command (update 39.77s, then query) |
| repowise | 225.3 | 886 | 313.2 | yes | 46.95 | command (update 44.99s, then query) |
| gortex | 129.8 | 2103 | 1070.1 | yes | 0.35 | watcher |
| serena | 71.3 | 917 | 138.4 | yes | 72.60 | command (update 33.40s, then query) |

**vue-core** @ d0b513eb463f

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.01 | command (update 0.00s, then query) |
| gittem | 0.1 (warm cache: 0.03) | 54 | 1.1 | NO | 0.31 (settled hub: 0.33) | watcher |
| sgx | 2.8 | 392 | 22.5 | yes | 0.87 | command (update 0.58s, then query) |
| codegraph | 3.8 | 601 | 44.4 | yes | 1.10 | command (update 1.00s, then query) |
| cbm | 2.4 | 191 | 31.0 | yes | 4.08 | command (update 2.04s, then query) |
| graphify | 4.4 | 156 | 9.9 | yes | 5.24 | command (update 5.06s, then query) |
| gitnexus | 30.2 | 1139 | 103.2 | yes | 16.98 | command (update 16.64s, then query) |
| repowise | 63.5 | 597 | 100.5 | yes | 20.41 | command (update 19.32s, then query) |
| gortex | 8.2 | 1086 | 169.4 | yes | 0.28 | watcher |
| serena | 6.3 | 301 | 32.4 | yes | 4.87 | command (update 2.20s, then query) |

**docusaurus** @ 5e9e1d051b22

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.02 | command (update 0.00s, then query) |
| gittem | 0.1 (warm cache: 0.04) | 50 | 1.0 | yes | 0.42 (settled hub: 0.31) | watcher |
| sgx | 4.6 | 452 | 36.6 | yes | 1.61 | command (update 0.96s, then query) |
| codegraph | 3.5 | 536 | 33.9 | yes | 1.34 | command (update 1.23s, then query) |
| cbm | 2.9 | 211 | 62.3 | yes | 4.36 | command (update 3.57s, then query) |
| graphify | 11.1 | 253 | 33.3 | yes | 12.36 | command (update 12.12s, then query) |
| gitnexus | 27.5 | 1237 | 131.2 | yes | 15.83 | command (update 15.45s, then query) |
| repowise | 70.8 | 562 | 154.9 | yes | 25.76 | command (update 24.33s, then query) |
| gortex | 17.3 | 1471 | 328.3 | yes | 0.38 | watcher |
| serena | 17.2 | 368 | 46.8 | yes | 6.15 | command (update 2.69s, then query) |

**preact** @ 13b0afb7a28a

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.01 | command (update 0.00s, then query) |
| gittem | 0.1 (warm cache: 0.02) | 46 | 0.5 | yes | 0.21 (settled hub: 0.21) | watcher |
| sgx | 1.5 | 328 | 8.3 | NO | 0.54 | command (update 0.34s, then query) |
| codegraph | 2.5 | 381 | 14.4 | yes | 0.98 | command (update 0.88s, then query) |
| cbm | 1.6 | 138 | 14.8 | yes | 2.32 | command (update 1.53s, then query) |
| graphify | 2.8 | 122 | 5.2 | yes | 1.33 | command (update 1.24s, then query) |
| gitnexus | 25.1 | 1100 | 87.5 | yes | 11.55 | command (update 11.22s, then query) |
| repowise | 16.1 | 347 | 36.4 | yes | 15.98 | command (update 14.92s, then query) |
| gortex | 3.5 | 552 | 58.0 | yes | 0.26 | watcher |
| serena | 3.8 | 165 | 10.5 | yes | 3.16 | command (update 1.58s, then query) |

**kubernetes** @ 241d4f5fce8a

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.07 | command (update 0.00s, then query) |
| gittem | 3.5 (warm cache: 0.89) | 679 | 50.0 | yes | 1.56 (settled hub: 0.99) | watcher |
| sgx | 250.2 | 5375 | 1833.6 | NO | 4.66 | command (update 3.45s, then query) |
| codegraph | 143.2 | 4704 | 1217.0 | yes | 48.12 | command (update 47.99s, then query) |
| cbm | 103.5 | 2357 | 1913.0 | yes | 70.71 | command (update 68.78s, then query) |
| graphify | 898.8 | 7239 | 1844.2 | NO | not reflected | command (update 15.86s, then query) |
| gitnexus | 755.2 (failed) | 5912 | 436.1 | – | – |  |
| repowise | – (timeout) | – | – | – | – |  |
| gortex | – (timeout) | 4254 | – | – | – |  |
| serena | – (timeout) | – | – | – | – |  |

**vscode** @ e5a173e92971

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.05 | command (update 0.00s, then query) |
| gittem | 8.6 (warm cache: 1.67) | 1313 | 87.9 | yes | not reflected (settled hub: not reflected) | watcher |
| sgx | 210.2 | 7007 | 1524.7 | yes | 39.02 | command (update 32.40s, then query) |
| codegraph | 516.0 | 8955 | 2600.3 | yes | 82.42 | command (update 82.15s, then query) |
| cbm | 182.9 | 3067 | 2218.6 | yes | 147.33 | command (update 145.83s, then query) |
| graphify | 468.8 | 5231 | 707.4 | NO | not reflected | command (update 6.49s, then query) |
| gitnexus | – (timeout) | – | – | – | – |  |
| repowise | – (timeout) | – | – | – | – |  |
| gortex | – (timeout) | 4590 | – | – | – |  |
| serena | 29.1 | 2274 | 152.0 | yes | not reflected | command (update 50.26s, then query) |

**home-assistant** @ 6f328217040f

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 6 | 0.0 | yes | 0.06 | command (update 0.00s, then query) |
| gittem | 4.6 (warm cache: 1.13) | 906 | 70.9 | yes | 1.58 (settled hub: 1.00) | watcher |
| sgx | 173.2 | 4398 | 1361.0 | yes | 86.43 | command (update 84.98s, then query) |
| codegraph | 160.3 | 6399 | 1344.8 | NO | 62.52 | command (update 62.38s, then query) |
| cbm | 70.2 | 3239 | 2493.4 | yes | 76.93 | command (update 76.07s, then query) |
| graphify | 405.5 | 5620 | 1488.7 | NO | not reflected | command (update 8.48s, then query) |
| gitnexus | 981.2 (failed) | 6133 | 557.3 | – | – |  |
| repowise | – (timeout) | – | – | – | – |  |
| gortex | – (timeout) | 3796 | – | – | – |  |
| serena | 399.1 | 5988 | 641.6 | yes | 104.20 | command (update 64.08s, then query) |

**roslyn** @ 567f4b123d50

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.07 | command (update 0.00s, then query) |
| gittem | 10.0 (warm cache: 1.74) | 1201 | 81.9 | yes | 2.10 (settled hub: 1.85) | watcher |
| sgx | 437.9 | 7758 | 1620.7 | yes | 13.00 | command (update 9.35s, then query) |
| codegraph | 482.9 | 9470 | 2588.8 | yes | 67.23 | command (update 67.03s, then query) |
| cbm | 179.6 | 3734 | 2939.4 | yes | 185.28 | command (update 184.36s, then query) |
| graphify | 421.4 | 6956 | 2387.5 | NO | not reflected | command (update 15.35s, then query) |
| gitnexus | 800.2 (failed) | 5968 | 465.9 | – | – |  |
| repowise | – (timeout) | – | – | – | – |  |
| gortex | – (timeout) | 3941 | – | – | – |  |
| serena | 1.5 (failed) | 98 | 0.0 | – | – |  |

**prometheus** @ 16bba78f1549

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.01 | command (update 0.00s, then query) |
| gittem | 0.3 (warm cache: 0.05) | 94 | 2.8 | yes | not reflected (settled hub: 0.21) | watcher |
| sgx | 6.5 | 526 | 66.0 | yes | 1.18 | command (update 0.75s, then query) |
| codegraph | 5.9 | 1032 | 67.4 | yes | 2.69 | command (update 2.58s, then query) |
| cbm | 7.1 | 766 | 184.8 | yes | 8.06 | command (update 6.30s, then query) |
| graphify | 12.8 | 286 | 55.1 | yes | 8.97 | command (update 8.68s, then query) |
| gitnexus | 101.6 | 2300 | 183.8 | yes | 46.92 | command (update 46.43s, then query) |
| repowise | 160.4 | 665 | 207.8 | yes | 49.12 | command (update 42.29s, then query) |
| gortex | 99.8 | 1997 | 650.3 | yes | 1.75 | watcher |
| serena | 93.9 | 1800 | 22.1 | yes | 6.82 | command (update 3.31s, then query) |

**hugo** @ 83235262d06a

| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |
|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.0 | yes | 0.13 | command (update 0.00s, then query) |
| gittem | 2.4 (warm cache: 0.05) | 64 | 2.0 | yes | 0.32 (settled hub: 0.32) | watcher |
| sgx | 10.0 | 504 | 53.8 | yes | 1.05 | command (update 0.73s, then query) |
| codegraph | 5.5 | 775 | 54.7 | yes | 1.81 | command (update 1.71s, then query) |
| cbm | 4.2 | 280 | 77.1 | yes | 5.33 | command (update 4.55s, then query) |
| graphify | 12.1 | 275 | 46.0 | yes | 13.76 | command (update 13.48s, then query) |
| gitnexus | 63.9 | 1911 | 158.9 | yes | 33.67 | command (update 33.32s, then query) |
| repowise | 75.7 | 653 | 186.5 | yes | 40.78 | command (update 39.45s, then query) |
| gortex | 70.3 | 1351 | 478.9 | yes | 0.39 | watcher |
| serena | 90.2 | 1081 | 16.3 | yes | 9.33 | command (update 4.89s, then query) |

### B2

**hugo**

| Arm | n functions | callers predicted | gold callers | precision (micro) | recall (micro) | file precision (mean) | file recall (mean) | errors |
|---|---|---|---|---|---|---|---|---|
| plain | 30 | 1346 | 61 | 0.04 | 0.95 | 0.52 | 1.00 | 0 |
| gittem | 30 | 61 | 61 | 1.00 | 1.00 | 1.00 | 1.00 | 0 |
| sgx | 30 | 17 | 61 | 1.00 | 0.28 | 1.00 | 0.40 | 0 |
| codegraph | 30 | 47 | 61 | 0.89 | 0.69 | 0.88 | 0.83 | 0 |
| cbm | 30 | 44 | 61 | 0.91 | 0.66 | 0.97 | 0.78 | 0 |
| graphify | 30 | 358 | 61 | 0.16 | 0.92 | 0.68 | 0.83 | 0 |
| gitnexus | 30 | 41 | 61 | 0.88 | 0.59 | 1.00 | 0.71 | 0 |
| repowise | 30 | 52 | 61 | 0.81 | 0.69 | 0.94 | 0.74 | 0 |
| gortex | 30 | 194 | 61 | 0.30 | 0.95 | 0.67 | 0.98 | 0 |
| serena | 30 | 60 | 61 | 0.95 | 0.93 | 1.00 | 0.97 | 1 |

**prometheus**

| Arm | n functions | callers predicted | gold callers | precision (micro) | recall (micro) | file precision (mean) | file recall (mean) | errors |
|---|---|---|---|---|---|---|---|---|
| plain | 30 | 918 | 89 | 0.09 | 0.98 | 0.52 | 1.00 | 0 |
| gittem | 30 | 83 | 89 | 1.00 | 0.93 | 1.00 | 0.93 | 0 |
| sgx | 30 | 11 | 89 | 1.00 | 0.12 | 1.00 | 0.20 | 0 |
| codegraph | 30 | 101 | 89 | 0.82 | 0.93 | 0.89 | 0.88 | 0 |
| cbm | 30 | 87 | 89 | 0.94 | 0.92 | 0.97 | 0.82 | 0 |
| graphify | 30 | 465 | 89 | 0.19 | 0.98 | 0.71 | 0.93 | 0 |
| gitnexus | 30 | 68 | 89 | 1.00 | 0.76 | 1.00 | 0.69 | 0 |
| repowise | 30 | 73 | 89 | 0.96 | 0.79 | 1.00 | 0.66 | 0 |
| gortex | 30 | 88 | 89 | 1.00 | 0.99 | 1.00 | 0.97 | 0 |
| serena | 30 | 85 | 89 | 0.81 | 0.78 | 1.00 | 0.93 | 2 |

### B4

**astropy** (342 test files)

| Arm | n commits | recall (mean) | commits with all changed tests found | test files predicted (median) | whole suite (said or selected) | precision vs changed tests (mean, where predicted) | errors |
|---|---|---|---|---|---|---|---|
| plain | 20 | 0.40 | 7 | 2 | 0 | 0.33 | 0 |
| gittem | 20 | 1.00 | 20 | 222 | 5 | 0.17 | 0 |
| sgx | 20 | 0.15 | 3 | 0 | 0 | 1.00 | 0 |
| codegraph | 20 | 1.00 | 20 | 283 | 0 | 0.01 | 0 |
| cbm | 20 | 1.00 | 20 | 341 | 20 | 0.00 | 0 |
| repowise | 20 | 1.00 | 20 | 341 | 19 | 0.01 | 0 |
| gortex | 20 | 0.88 | 17 | 8 | 0 | 0.30 | 0 |

**scikit-learn** (230 test files)

| Arm | n commits | recall (mean) | commits with all changed tests found | test files predicted (median) | whole suite (said or selected) | precision vs changed tests (mean, where predicted) | errors |
|---|---|---|---|---|---|---|---|
| plain | 20 | 0.17 | 3 | 2 | 0 | 0.18 | 0 |
| gittem | 20 | 0.60 | 11 | 34 | 6 | 0.05 | 0 |
| sgx | 20 | 0.10 | 1 | 4 | 0 | 0.14 | 0 |
| codegraph | 20 | 0.30 | 5 | 153 | 0 | 0.01 | 0 |
| cbm | 20 | 1.00 | 20 | 230 | 20 | 0.00 | 0 |
| repowise | 20 | 0.38 | 7 | 0 | 19 | 0.03 | 0 |
| gortex | 20 | 0.07 | 1 | 0 | 0 | 0.23 | 0 |
