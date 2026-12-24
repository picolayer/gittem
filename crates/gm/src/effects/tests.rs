//! Reading side effects from shell commands, matching their undo, and keeping the ledger.

use super::*;

fn one(cmd: &str, output: &str) -> Effect {
    let mut e = recognize(cmd, output);
    assert_eq!(e.len(), 1, "{cmd}: {e:?}");
    e.remove(0)
}

fn undo(cmd: &str, output: &str) -> String {
    one(cmd, output).undo.unwrap_or_default()
}

#[test]
fn reads_what_a_command_leaves_outside_the_repository() {
    let pr = one("gh pr create --fill", "Creating pull request\nhttps://github.com/acme/app/pull/42\n");
    assert_eq!((pr.kind.as_str(), pr.what.as_str()), ("pull_request", "opened pull request #42"));
    assert_eq!(pr.undo.as_deref(), Some("gh pr close https://github.com/acme/app/pull/42"));
    assert_eq!(pr.url.as_deref(), Some("https://github.com/acme/app/pull/42"));
    // Without the URL in the output, nothing is known to undo.
    assert!(recognize("gh pr create --fill", "aborted").is_empty());

    let pushed = recognize(
        "git push -u origin feat/x && git push origin v1.2.0",
        " * [new branch]      feat/x -> feat/x\n * [new tag]         v1.2.0 -> v1.2.0\n",
    );
    let undos: Vec<_> = pushed.iter().filter_map(|e| e.undo.as_deref()).collect();
    assert_eq!(undos, ["git push origin --delete feat/x", "git push origin --delete v1.2.0"]);

    assert_eq!(undo("docker run -d --name pg -p 5432:5432 postgres:17", ""), "docker rm -f pg");
    let id = "a".repeat(64);
    assert_eq!(undo("docker run --rm -d redis", &id), format!("docker rm -f {}", &id[..12]));
    assert!(recognize("docker run --rm alpine echo hi", "").is_empty(), "not detached: it ended with the command");
    let compose = one("cd infra && docker compose -f dev.yml up -d", "");
    assert_eq!((compose.undo.as_deref(), compose.here), (Some("docker compose -f dev.yml down"), true));
    assert!(recognize("docker compose up", "").is_empty());

    assert_eq!(undo("createdb -h localhost -U me scratch_db", ""), "dropdb -h localhost -U me scratch_db");
    assert_eq!(undo("psql -c 'CREATE DATABASE t1'", ""), "dropdb t1");
    let kept = one("APP_TEST_KEEP_DB=1 uv run pytest tests/db", "");
    assert_eq!((kept.kind.as_str(), kept.undo), ("kept_data", None));

    assert_eq!(undo("npm install -g @acme/cli", ""), "npm uninstall -g @acme/cli");
    assert_eq!(undo("cargo install ripgrep --locked", ""), "cargo uninstall ripgrep");
    assert!(recognize("npm install left-pad", "").is_empty(), "a project dependency is in the repository");

    assert_eq!(undo("kubectl apply -f k8s/dev.yaml -n dev", ""), "kubectl delete -f k8s/dev.yaml -n dev");
    assert_eq!(undo("kubectl create secret generic api-key --from-literal=a=b", ""), "kubectl delete secret api-key");
    assert_eq!(undo("helm upgrade --install web ./chart -n dev", ""), "helm uninstall web -n dev");
    assert_eq!(undo("kind create cluster --name scratch", ""), "kind delete cluster --name scratch");

    assert_eq!(undo("aws s3 mb s3://scratch-bucket --profile dev", ""), "aws s3 rb s3://scratch-bucket --profile dev");
    assert_eq!(undo("aws s3 cp out.json s3://b/out.json", ""), "aws s3 rm s3://b/out.json");
    assert!(recognize("aws s3 cp s3://b/out.json .", "").is_empty(), "a download changes nothing there");
    assert!(recognize("aws s3 ls s3://b", "").is_empty());
    assert_eq!(one("aws lambda update-function-code --function-name f --zip-file fileb://f.zip", "").kind, "cloud");
    assert!(recognize("aws sts get-caller-identity", "").is_empty());

    assert_eq!(
        undo("vercel deploy", "Preview: https://app-abc123.vercel.app"),
        "vercel remove https://app-abc123.vercel.app --yes"
    );
    assert!(recognize("vercel --version", "").is_empty());

    let bg = one("nohup npm run dev > dev.log 2>&1 &", "");
    assert_eq!(bg.kind, "background");
    // What stops it is found from its process (`locate`), never a pattern others match too.
    assert_eq!((bg.undo, bg.argv.join(" ").as_str()), (None, "npm run dev"));
    // A here-document's body is text: its `&` doesn't send anything to the background.
    assert!(recognize("python3 - <<'EOF'\nlet v = to_value(&idx) & 1;\nEOF\n", "").is_empty());
    assert_eq!(one("python -m http.server 8000 &", "").kind, "background");
    assert!(recognize("gm wait --pr 4 --until ready &", "").is_empty(), "it ends on its own");
    assert!(recognize("make build && make test", "").is_empty());
    assert_eq!(one("(npm run dev) >dev.log 2>&1 &", "").argv, ["npm", "run", "dev"]);
    assert_eq!(undo("tmux new -d -s api 'make run'", ""), "tmux kill-session -t api");
    assert_eq!(undo("git worktree add ../wt-fix -b fix", ""), "git worktree remove ../wt-fix");
}

#[test]
fn sees_when_a_command_undoes_one() {
    assert!(undoes("gh pr close 42 --comment 'not needed'", "gh pr close https://github.com/acme/app/pull/42"));
    assert!(!undoes("gh pr merge 42", "gh pr close https://github.com/acme/app/pull/42"));
    assert!(undoes("docker stop pg; docker rm pg", "docker rm -f pg"));
    assert!(!undoes("docker rm other", "docker rm -f pg"));
    assert!(undoes("kill -9 4312", "kill 4312") && !undoes("kill 431", "kill 4312"));
    assert!(undoes("cd infra && docker compose -f dev.yml down -v", "docker compose -f dev.yml down"));
    assert!(undoes("sudo dropdb -h localhost -U me scratch_db", "dropdb -h localhost -U me scratch_db"));
    assert!(!undoes("dropdb -U me scratch_db", "dropdb -h db.internal -U me scratch_db"), "maybe another server");
    assert!(may_undo("docker compose down"));
    assert!(may_undo("pkill -f vite"));
    assert!(!may_undo("cargo test -p gm"));
    assert!(leftover("container") && !leftover("pull_request"));
}

#[test]
fn keeps_one_open_entry_per_effect_and_closes_what_is_undone() {
    let dir = std::env::temp_dir().join(format!("gm-effects-{}", uuid::Uuid::new_v4().simple()));
    let file = dir.join("hub-effects.json");
    let store = Store::open(Some(file.clone()));
    let who = Who { session: Some("s1".into()), cwd: Some("/w".into()), ..Default::default() };
    let pg = recognize("docker run -d --name pg postgres", "");
    assert_eq!(store.record(&who, pg.clone()).len(), 1);
    assert!(store.record(&who, pg).is_empty(), "the same container twice is one entry");
    store.record(&who, recognize("createdb scratch", ""));
    let other = Who { session: Some("s2".into()), ..Default::default() };
    assert_eq!(store.undone_by(&other, "docker rm -f pg"), 0, "another session's undo isn't this one's");
    assert_eq!(store.undone_by(&who, "docker rm -f pg"), 1);
    let open: Vec<_> = Store::open(Some(file)).list(Entry::open).into_iter().map(|e| e.effect.undo.unwrap()).collect();
    assert_eq!(open, ["dropdb scratch"], "closed and kept on disk");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reads_what_public_repositories_ci_and_docs_do() {
    // Commands found in public repositories' CI files, Makefiles and docs (bench/features).
    assert_eq!(one("gh pr merge --squash 42", "").what, "merged pull request 42");
    assert_eq!(one("gh pr merge --auto --squash", "").what, "merged the branch's pull request");
    assert_eq!(one("gh workflow run --ref main release.yml", "").what, "started workflow `release.yml`");
    // A trailing comment isn't more packages.
    assert_eq!(undo("uv tool install ruff@latest  # Install Ruff globally.", ""), "uv tool uninstall ruff@latest");
    let apt = recognize("sudo apt-get install -y --no-install-recommends libssl-dev pkg-config", "");
    let undos: Vec<_> = apt.iter().filter_map(|e| e.undo.as_deref()).collect();
    assert_eq!(undos, ["sudo apt-get remove libssl-dev", "sudo apt-get remove pkg-config"]);
    assert_eq!(undo("dnf install -y gcc", ""), "sudo dnf remove gcc");
    assert_eq!(one("npm publish --tag next", "").kind, "release");
    assert!(recognize("npm publish --dry-run", "").is_empty());
    assert_eq!(
        undo("gh release upload v1.2.0 dist/app.tar.gz --clobber", ""),
        "gh release delete-asset v1.2.0 app.tar.gz --yes"
    );
    assert_eq!(undo("go install ./cmd/promtool/.", ""), "rm \"$(go env GOPATH)/bin/promtool\"");
    assert!(recognize("go install ./...", "").is_empty());
    assert!(recognize("GO111MODULE=on go install github.com/prometheus/prometheus/cmd/...", "").is_empty());
    // The current module's package, by its path: no `@version`.
    assert_eq!(undo("go install golang.org/x/tools/cmd/goimports", ""), "rm \"$(go env GOPATH)/bin/goimports\"");
}

#[test]
fn reads_through_wrappers_and_case_arms() {
    // The names come from a file.
    let e = one("xargs -a .github/workflows/data/apt-packages.txt sudo apt install -y --no-install-recommends", "");
    assert_eq!(e.what, "installed the packages `xargs` read from `.github/workflows/data/apt-packages.txt`");
    assert_eq!(e.undo.as_deref(), Some("xargs -a .github/workflows/data/apt-packages.txt sudo apt-get remove"));
    // From the input, with options.
    let e = one("cat deps.txt | xargs -r -n 1 brew install", "");
    assert_eq!(e.what, "installed the packages `xargs` read from its input");
    assert_eq!(e.undo, None);
    // Named on xargs's command line.
    assert_eq!(undo("echo | xargs -I {} sudo apt-get install -y jq", ""), "sudo apt-get remove jq");
    // A `case` arm.
    let dnf = recognize("dnf)  dnf install -y git make ;;", "");
    let undos: Vec<_> = dnf.iter().filter_map(|e| e.undo.as_deref()).collect();
    assert_eq!(undos, ["sudo dnf remove git", "sudo dnf remove make"]);
    // Retry scripts, timeout and nice run the command after their own options.
    assert_eq!(
        undo("./build/azure-pipelines/linux/apt-retry.sh sudo apt-get install -y rpm", ""),
        "sudo apt-get remove rpm"
    );
    assert_eq!(undo("retry -t 3 -- npm install -g typescript", ""), "npm uninstall -g typescript");
    assert_eq!(undo("timeout 300 sudo apt-get install -y jq", ""), "sudo apt-get remove jq");
    assert_eq!(undo("nice -n 10 pipx install black", ""), "pipx uninstall black");
    // A command that only looks like a case label isn't one.
    assert!(recognize("echo done)", "").is_empty());
    // Shell keywords before the command.
    assert_eq!(undo("if ! command -v jq; then sudo apt-get install -y jq; fi", ""), "sudo apt-get remove jq");
    assert_eq!(undo("until npm install -g pnpm; do sleep 5; done", ""), "npm uninstall -g pnpm");
}

#[test]
fn a_graphql_query_is_a_read() {
    // gh sends every GraphQL request as a POST.
    assert!(recognize("gh api graphql -f query='query { viewer { login } }'", "").is_empty());
    assert!(recognize("gh api graphql -F owner=x -f query='{ repository(owner: $owner) { id } }'", "").is_empty());
    assert!(recognize("gh api graphql -f query='query { a { mutationTestingResult } }'", "").is_empty());
    let e = one(
        "gh api graphql -f query='mutation($id: ID!) { addStar(input: {starrableId: $id}) { clientMutationId } }'",
        "",
    );
    assert_eq!(e.what, "changed GitHub: GraphQL mutation `addStar`");
    // REST is still read by its method.
    assert_eq!(one("gh api -X DELETE repos/o/r/labels/x", "").what, "changed GitHub: DELETE `repos/o/r/labels/x`");
}

#[test]
fn stopping_a_container_that_removes_itself_undoes_it() {
    let store = Store::open(None);
    let who = Who { session: Some("s1".into()), ..Default::default() };
    store.record(&who, recognize("docker run -d --rm --name soup redis", ""));
    store.record(&who, recognize("docker run -d --name bread redis", ""));
    assert_eq!(store.undone_by(&who, "docker stop bread"), 0, "it is still there, stopped");
    assert_eq!(store.undone_by(&who, "docker stop -t 2 soup"), 1);
}

#[test]
fn a_downloaded_image_is_an_effect() {
    let out = "Unable to find image 'redis:7' locally\n7: Pulling from library/redis\n\
               Status: Downloaded newer image for redis:7\n";
    let run = recognize("docker run --rm redis:7 redis-cli --version", out);
    assert_eq!(run.len(), 1, "{run:?}");
    assert_eq!((run[0].kind.as_str(), run[0].undo.as_deref()), ("image", Some("docker rmi redis:7")));
    assert_eq!(undo("docker pull -q redis:7", "docker.io/library/redis:7\n"), "docker rmi redis:7");
    assert!(recognize("docker pull redis:7", "Status: Image is up to date for redis:7\n").is_empty());
    assert!(!leftover("image") && may_undo("docker rmi redis:7"));
}

#[test]
fn fills_in_the_variables_a_command_line_sets() {
    let e = one("P=jobs/lunch.plist; launchctl load \"$P\"", "");
    assert_eq!(e.what, "loaded `jobs/lunch.plist` into launchd");
    assert_eq!(e.undo.as_deref(), Some("launchctl unload jobs/lunch.plist"));
    assert!(undoes("P=jobs/lunch.plist; launchctl unload ${P}", "launchctl unload jobs/lunch.plist"));
    let post = one("export R=repos/acme/menu\ngh api -X POST $R/issues/3/comments -f body=ok", "");
    assert_eq!(post.what, "changed GitHub: POST `repos/acme/menu/issues/3/comments`");
    // Set somewhere else: said, and no undo that means nothing in another shell.
    let e = one("docker run -d --name $NAME redis", "");
    assert!(e.undo.is_none() && e.what.ends_with("(`$NAME`: set elsewhere, value not known)"), "{e:?}");
    let e = one("D=$(mktemp -d); git worktree add $D", "");
    assert!(e.undo.is_none() && e.what.contains("`$D`: set elsewhere"), "{e:?}");
    assert_eq!(
        undo("launchctl load $HOME/Library/LaunchAgents/lunch.plist", ""),
        "launchctl unload \"$HOME/Library/LaunchAgents/lunch.plist\""
    );
}

#[test]
fn closes_what_is_gone_from_the_machine() {
    let dir = std::env::temp_dir().join(format!("gm-gone-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::create_dir_all(dir.join("kept")).unwrap();
    let store = Store::open(None);
    let who = |cwd: &std::path::Path| Who {
        session: Some("s1".into()),
        cwd: Some(cwd.display().to_string()),
        ..Default::default()
    };
    store.record(&who(&dir.join("app")), recognize("git worktree add ../kept", ""));
    store.record(&who(&dir.join("app")), recognize("git worktree add ../removed", ""));
    // Another machine's paths say nothing here.
    store.record(&who(std::path::Path::new("/no-such-machine/app")), recognize("git worktree add ../far", ""));
    store.close_gone(Some("s1"), std::time::Duration::ZERO);
    let closed: Vec<_> = store.list(|e| !e.open()).into_iter().filter_map(|e| e.effect.undo).collect();
    assert_eq!(closed, ["git worktree remove ../removed"]);
    let _ = std::fs::remove_dir_all(dir);
}

/// What a hook reads of a command that succeeded.
fn read(cmd: &str, output: &str) -> Vec<String> {
    recognize_in(cmd, output, true, None).into_iter().map(|e| e.undo.unwrap_or(e.what)).collect()
}

#[test]
fn reads_commands_inside_others_and_each_ones_address() {
    let i = |n: u32| format!("https://github.com/acme/garden/issues/{n}");
    let close = |n: u32| format!("gh issue close {}", i(n));
    assert_eq!(read("url=$(gh issue create -t a); echo \"$url\"", &i(2)), [close(2)]);
    assert_eq!(
        read("gh issue create -t a; gh issue create -t b", &format!("{}\n{}\n", i(4), i(5))),
        [close(4), close(5)]
    );
    let both = format!("https://github.com/acme/garden/pull/9\n{}\n", i(6));
    assert_eq!(
        read("PR=`gh pr create --fill`; gh issue create -t a; echo $PR", &both),
        ["gh pr close https://github.com/acme/garden/pull/9".to_string(), close(6)]
    );
    // A loop: over written-out words, and over what another command lists.
    let two = format!("{}\n{}\n", i(6), i(7));
    assert_eq!(read("for t in x y; do gh issue create -t $t; done", &two), [close(6), close(7)]);
    assert_eq!(read("cat t.txt | while read t; do gh issue create -t \"$t\"; done", &two), [close(6), close(7)]);
    // Its address went into another command.
    let lost = read("N=$(gh issue create -t 'Wilted beds' | grep -o \"[0-9]*$\"); echo \"$N\"", "3\n");
    assert_eq!(lost, ["opened an issue \"Wilted beds\", whose address isn't in the output"]);
    // It opened nothing, or that isn't known.
    let exists = "a pull request for branch \"beds\" already exists:\nhttps://github.com/acme/garden/pull/3\n";
    assert_eq!(read("gh pr create --fill || true", exists), [""; 0]);
    assert_eq!(read("gh issue create --web; ls", ""), [""; 0]);
    assert!(recognize_in("gh issue create -t a; false", "", false, None).is_empty());
}

#[test]
fn reads_a_loop_over_written_out_words() {
    let cmd = "for n in a b c; do git worktree add -b x/$n dir/$n; done";
    assert_eq!(read(cmd, ""), ["a", "b", "c"].map(|n| format!("git worktree remove dir/{n}")));
}

#[test]
fn what_a_line_undoes_itself_isnt_left() {
    assert_eq!(read("docker run -d --name soup redis && make test; docker rm -f soup", ""), [""; 0]);
    assert_eq!(read("docker rm -f soup; docker run -d --name soup redis", ""), ["docker rm -f soup"]);
}

#[test]
fn an_undo_runs_where_the_command_did() {
    let t = std::env::temp_dir().join(format!("gm-fxdir-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(t.join("infra")).unwrap();
    let e = recognize_in("cd infra && docker compose up -d", "", true, Some(&t)).remove(0);
    assert_eq!(e.dir.as_deref(), t.canonicalize().unwrap().join("infra").to_str());
    assert_eq!(recognize_in("docker compose up -d", "", true, Some(&t))[0].dir, None);
    std::fs::remove_dir_all(&t).unwrap();
}

#[test]
fn a_merged_pull_request_is_no_longer_open() {
    let store = Store::open(None);
    for n in [4, 5] {
        let out = format!("https://github.com/acme/menu/pull/{n}\n");
        store.record(&Who::default(), recognize("gh pr create --fill", &out));
    }
    store.close_pulls(|url| Some(if url.ends_with("/4") { "merged" } else { "open" }.into()));
    let open: Vec<_> = store.list(Entry::open).into_iter().filter_map(|e| e.effect.url).collect();
    assert_eq!(open, ["https://github.com/acme/menu/pull/5"]);
}

#[test]
fn what_a_session_was_told_outlives_the_hub() {
    let dir = std::env::temp_dir().join(format!("gm-told-{}", uuid::Uuid::new_v4().simple()));
    let file = dir.join("hub-effects.json");
    let store = Store::open(Some(file.clone()));
    let who = Who { session: Some("s1".into()), ..Default::default() };
    let first = store.record(&who, recognize("docker run -d --name soup redis", ""));
    store.record(&who, recognize("docker run -d --name bread redis", ""));
    store.told(&[&first[0].id]);
    let told: Vec<_> = Store::open(Some(file.clone())).list(|e| e.told).into_iter().map(|e| e.id).collect();
    assert_eq!(told, [first[0].id.clone()]);
    // An entry of an earlier version, with a variable for a name.
    let old = std::fs::read_to_string(&file).unwrap().replace("bread", "$NAME");
    std::fs::write(&file, old).unwrap();
    let e = Store::open(Some(file)).list(|e| !e.told).remove(0);
    assert!(e.effect.undo.is_none() && e.effect.what.contains("value not known"), "{e:?}");
    let _ = std::fs::remove_dir_all(dir);
}
