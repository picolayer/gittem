#!/bin/bash
# Clone every tool fresh at the pinned commit (the commit seen in the survey).
set -u
cd ~/ctx/tools
while read name url commit; do
  [ -d "$name/.git" ] || git clone -q "$url" "$name"
  git -C "$name" checkout -q "$commit" && echo "$name $(git -C $name rev-parse HEAD)" || echo "$name CHECKOUT FAILED"
done <<'LIST'
sgx https://github.com/TimMikeladze/sgx 08800ea396d55bd6718e6b9027a5b39f75c6908c
codegraph https://github.com/colbymchenry/codegraph 6b9839fe13e62d8ea2836f49dbd043b0ef05b398
cbm https://github.com/DeusData/codebase-memory-mcp 60263f0e6e70abfd5d2a8bd8d9bca36bc723f5bc
graphify https://github.com/Graphify-Labs/graphify 08d047a1e1e3f6fb7369e866bc8e335aeb48feb3
gitnexus https://github.com/abhigyanpatwari/GitNexus 96ba9a46f225bafe4d115051975c1ab717d19a37
repowise https://github.com/repowise-dev/repowise 280fee0d5d6d1087b5478a8c0a3829bf07e6194c
gortex https://github.com/zzet/gortex 23f8680090417d87c783639e39f155c0e980083d
serena https://github.com/oraios/serena 15c49a362957deeb31adacabe482ec1e32b1667c
LIST
