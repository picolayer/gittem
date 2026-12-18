#!/bin/bash
# B3 in four lanes, sized so the heavy indexers fit the VM's 12 GiB together.
# B3 scores retrieval; the update times it records are contended and only informational.
cd ~/ctx/harness
L=~/ctx/logs
( for a in plain gittem sgx codegraph cbm graphify gortex; do python3 b3.py $a > $L/b3-$a.log 2>&1; done ) &
( python3 b3.py serena > $L/b3-serena.log 2>&1 ) &
( python3 b3.py gitnexus > $L/b3-gitnexus.log 2>&1 ) &
( python3 b3.py repowise > $L/b3-repowise.log 2>&1 ) &
wait
echo B3-DONE
