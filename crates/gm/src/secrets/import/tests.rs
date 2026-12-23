//! Scripts, mapping files and examples invented for the tests, and what gm proposes from them.

use super::*;

/// The policy proposed for a script, what couldn't be worked out, and the YAML.
fn proposal(lang: Lang, text: &str) -> (Policy, Vec<String>, String) {
    let p = propose::propose(&script::read(lang, text), "a script");
    (serde_yaml_ng::from_str(&p.yaml).unwrap_or_else(|e| panic!("{e}\n{}", p.yaml)), p.notes, p.yaml)
}

fn gives(lang: Lang, text: &str) -> Vec<String> {
    let f = script::read(lang, text);
    let mut v: Vec<String> = f.gives.iter().map(|g| format!("{}/{}={}", g.folder, g.env, g.secret)).collect();
    v.sort();
    v
}

#[test]
fn a_shell_script_with_a_function_and_two_files() {
    let (p, notes, yaml) = proposal(
        Lang::Shell,
        r#"#!/usr/bin/env bash
set -euo pipefail
STAGE=${1:-development}   # development, test or production
case "$STAGE" in
  development|test|production) ;;
  *) echo "usage: $0 <stage>"; exit 1 ;;
esac
PREFIX=$(echo "$STAGE" | tr '[:lower:]' '[:upper:]')
ROOT=$(git rev-parse --show-toplevel)

fetch() {
  local name="$1"
  secrets-manager-read --region eu-west-1 --profile bookshop \
    --secret-id "${PREFIX}_${name}" --query SecretString --output text
}

cat > "$ROOT/.env" <<EOF
DATABASE_URL=$(fetch DATABASE_URL)
PAYMENTS_API_KEY=$(fetch PAYMENTS_API_KEY)
API_PORT=8080
EOF

{
  echo "SESSION_KEY=$(fetch STOREFRONT_SESSION_KEY)"
  echo "MAPS_TOKEN=$(fetch STOREFRONT_MAPS_TOKEN)"
  echo "PAYMENTS_API_KEY=$(fetch PAYMENTS_API_KEY)"
} > "$ROOT/storefront/.env.local"
"#,
    );
    assert_eq!(p.stages, ["development", "test", "production"], "{yaml}");
    assert_eq!(p.default_stage.as_deref(), Some("development"));
    assert_eq!((p.source.region.as_deref(), p.source.profile.as_deref()), (Some("eu-west-1"), Some("bookshop")));
    assert_eq!(p.apps.len(), 1, "{yaml}");
    assert_eq!((p.apps[0].path.as_str(), p.apps[0].strip_prefix.as_deref()), ("storefront", Some("STOREFRONT_")));
    assert_eq!(p.apps[0].share, ["PAYMENTS_API_KEY"]);
    assert_eq!(p.values["test"]["API_PORT"], "8080");
    assert!(p.cross_stage.is_empty() && notes.is_empty(), "{notes:?}\n{yaml}");
    assert!(yaml.contains("#   DATABASE_URL PAYMENTS_API_KEY"), "{yaml}");
}

#[test]
fn shell_loops_over_names_and_pairs() {
    let v = gives(
        Lang::Shell,
        r#"
STAGE=$1
NAMES=(DATABASE_URL "MAIL_TOKEN")
for n in "${NAMES[@]}"; do
  value=$(secrets-manager-read --secret-id "${STAGE^^}_$n" --output text)
  echo "$n=$value" >> .env
done
for pair in MAPS_KEY:GEO_MAPS_KEY SEARCH_KEY:CATALOG_SEARCH_KEY; do
  echo "${pair%%:*}=$(secrets-manager-read --secret-id "${STAGE^^}_${pair##*:}")" >> web/.env
done
"#,
    );
    assert_eq!(
        v,
        [
            "/DATABASE_URL={STAGE}_DATABASE_URL",
            "/MAIL_TOKEN={STAGE}_MAIL_TOKEN",
            "web/MAPS_KEY={STAGE}_GEO_MAPS_KEY",
            "web/SEARCH_KEY={STAGE}_CATALOG_SEARCH_KEY"
        ]
    );
}

#[test]
fn a_shell_function_that_writes_too() {
    let v = gives(
        Lang::Shell,
        r#"
put() {
  local value
  value=$(secrets-manager-read --secret-id "${STAGE}_$2" --output text)
  echo "$1=$value" >> "$3"
}
put API_KEY LIBRARY_API_KEY api/.env
put MAIL_KEY MAIL_KEY .env
"#,
    );
    assert_eq!(v, ["/MAIL_KEY={STAGE}_MAIL_KEY", "api/API_KEY={STAGE}_LIBRARY_API_KEY"]);
}

#[test]
fn shell_words_quoted_in_parts_and_printf() {
    let text = r#"
case "$1" in dev) P=DEV ;; prod) P=PROD ;; esac
get_param() { read-secrets-manager --secret-id "$P"_"$1" | jq -r .SecretString; }
write() {
    printf '%s=%s\n' "$1" "$(get_param "$2")" >> "$FILE"
}
FILE=apps/kiosk/.env.local
write KIOSK_TOKEN KIOSK_TOKEN
write MAP_KEY SHARED_MAP_KEY
printf 'ERRORS_KEY=%s\n' "$(get_param ERRORS_KEY)" >> .env
"#;
    let want = [
        "/ERRORS_KEY={STAGE}_ERRORS_KEY",
        "apps/kiosk/KIOSK_TOKEN={STAGE}_KIOSK_TOKEN",
        "apps/kiosk/MAP_KEY={STAGE}_SHARED_MAP_KEY",
    ];
    assert_eq!(gives(Lang::Shell, text), want);
    assert_eq!(script::read(Lang::Shell, text).stages, ["dev", "prod"]);
}

#[test]
fn a_python_script_with_mappings() {
    let text = r#"
"""Writes env files. Usage: pull_env.py [development|production]"""
import argparse, boto3
from pathlib import Path

ROOT = Path(__file__).parent.parent
FILES = {
    "api/.env": {"DATABASE_URL": "DATABASE_URL", "SMTP_PASSWORD": "MAIL_PASSWORD"},
    "web/.env.local": {"SESSION_SECRET": "WEB_SESSION_SECRET"},
}

parser = argparse.ArgumentParser()
parser.add_argument("--stage", choices=["development", "production"], default="development")
stage = parser.parse_args().stage
client = boto3.client("secretsmanager", region_name="us-east-2")

def get_secret(name: str) -> str:
    # one call per secret
    return client.get_secret_value(SecretId=f"{stage.upper()}_{name}")["SecretString"]

for path, names in FILES.items():
    lines = []
    for env, secret in names.items():
        lines.append(f"{env}={get_secret(secret)}")
    (ROOT / path).write_text("\n".join(lines))
"#;
    let f = script::read(Lang::Python, text);
    let v: Vec<String> = f.gives.iter().map(|g| format!("{}={}", g.env, g.secret)).collect();
    assert_eq!(
        v,
        [
            "DATABASE_URL={STAGE}_DATABASE_URL",
            "SMTP_PASSWORD={STAGE}_MAIL_PASSWORD",
            "SESSION_SECRET={STAGE}_WEB_SESSION_SECRET"
        ]
    );
    assert_eq!((f.stages.join(" "), f.region.as_deref()), ("development production".into(), Some("us-east-2")));
    let (p, _, yaml) = proposal(Lang::Python, text);
    assert_eq!(p.apps.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(), ["api", "web"], "{yaml}");
}

#[test]
fn python_variables_and_with_blocks() {
    let v = gives(
        Lang::Python,
        r#"
import boto3, os
sm = boto3.client("secretsmanager")
env = os.environ.get("ENVIRONMENT", "test")
db = sm.get_secret_value(SecretId="PRODUCTION_REPORTS_DB_URL")["SecretString"]
key = sm.get_secret_value(SecretId=env.upper() + "_WEATHER_KEY")["SecretString"]
with open("worker/.env", "w") as f:
    f.write(f"WEATHER_KEY={key}\n")
    f.write(f"REPORTS_DB_URL={db}\n")
"#,
    );
    assert_eq!(v, ["worker/REPORTS_DB_URL=PRODUCTION_REPORTS_DB_URL", "worker/WEATHER_KEY={STAGE}_WEATHER_KEY"]);
}

#[test]
fn javascript_with_a_list_and_an_object() {
    let text = r#"
import { SecretsManagerClient, GetSecretValueCommand } from "@aws-sdk/client-secrets-manager";
import { writeFileSync } from "node:fs";
import path from "node:path";

const stage = process.argv[2] ?? "dev"; // dev | staging
const client = new SecretsManagerClient({ region: "ap-southeast-2" });
const STAGES = ["dev", "staging"];

const secret = async (name) => {
  const r = await client.send(new GetSecretValueCommand({ SecretId: `${stage.toUpperCase()}_${name}` }));
  return r.SecretString;
};

const NAMES = ["TICKETS_API_KEY", "MAIL_TOKEN"];
const lines = await Promise.all(NAMES.map(async (n) => `${n}=${await secret(n)}`));
writeFileSync(".env", lines.join("\n"));

const site = {
  SESSION_KEY: await secret("SITE_SESSION_KEY"),
  "TICKETS_API_KEY": await secret("TICKETS_API_KEY"),
  NEXT_PUBLIC_URL: "http://localhost:3000",
};
writeFileSync(path.join(__dirname, "site", ".env.local"), format(site));
"#;
    assert_eq!(
        gives(Lang::Js, text),
        [
            "/MAIL_TOKEN={STAGE}_MAIL_TOKEN",
            "/TICKETS_API_KEY={STAGE}_TICKETS_API_KEY",
            "site/SESSION_KEY={STAGE}_SITE_SESSION_KEY",
            "site/TICKETS_API_KEY={STAGE}_TICKETS_API_KEY"
        ]
    );
    let (p, notes, yaml) = proposal(Lang::Js, text);
    assert_eq!((p.stages.join(" "), p.default_stage.as_deref()), ("dev staging".into(), Some("dev")), "{yaml}");
    assert_eq!(p.apps[0].strip_prefix.as_deref(), Some("SITE_"));
    assert_eq!(p.apps[0].values["staging"]["NEXT_PUBLIC_URL"], "http://localhost:3000");
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn what_it_cannot_work_out_is_said_and_never_repeated() {
    let (p, notes, yaml) = proposal(
        Lang::Shell,
        r#"
STAGE=dev
key=$(secrets-manager-read --secret-id "$(pick_name)" --output text)
echo "API_KEY=$(secrets-manager-read --secret-id bookshop/dev/api)" >> .env
echo "MAIL_KEY=$(secrets-manager-read --secret-id "${STAGE^^}_MAIL_KEY")" >> .env
echo "LEGACY_TOKEN=tok_9f8e7d6c5b4a" >> .env
token=$(vault kv get -field=token secret/app)
"#,
    );
    let all = notes.join("\n");
    assert!(all.contains("AWS region") && all.contains("Vault"), "{all}");
    assert!(all.contains("line 3") && all.contains("bookshop/dev/api"), "{all}");
    assert!(all.contains("line 6: LEGACY_TOKEN has a value written in the script"), "{all}");
    assert!(!all.contains("tok_9f8e") && !yaml.contains("tok_9f8e"));
    assert!(p.agents.deny.is_empty());
}

#[test]
fn personal_and_renamed_secrets() {
    let (p, notes, yaml) = proposal(
        Lang::Python,
        r#"
for stage in ["development", "production"]:
    pass
user = whoami()
def secret(n):
    return boto3.client("secretsmanager", "eu-north-1").get_secret_value(SecretId=n)["SecretString"]
out = {
    "DB_PASSWORD": secret(f"{stage.upper()}_DB_PASSWORD_{user}"),
    "SEARCH_KEY": secret(f"{stage.upper()}_CATALOG_KEY"),
    "TRACING_KEY": secret("TRACING_KEY"),
}
write(".env", out)
"#,
    );
    assert_eq!(p.personal[0].pattern, "^{STAGE}_DB_PASSWORD_(?P<user>[a-z0-9_-]+)$", "{yaml}");
    assert_eq!(p.personal[0].alias.as_deref(), Some("DB_PASSWORD"));
    let c = &p.cross_stage["production"][0];
    assert_eq!((c.from.as_str(), c.name.as_str(), c.alias.as_str()), ("production", "CATALOG_KEY", "SEARCH_KEY"));
    assert!(p.naming.shared);
    assert!(notes.iter().any(|n| n.contains("personal rule")), "{notes:?}");
}

#[test]
fn mapping_files_and_examples() {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(
        r#"
region: eu-west-2
development:
  .env: { API_KEY: DEVELOPMENT_API_KEY, OLD: 'k3y+value=' }
  web/.env.local: { API_KEY: DEVELOPMENT_WEB_API_KEY }
production:
  .env: { API_KEY: PRODUCTION_API_KEY }
"#,
    )
    .unwrap();
    let f = mapping(&v);
    assert_eq!(f.stages, ["development", "production"]);
    let g: Vec<String> = f.gives.iter().map(|g| format!("{}/{}={}", g.folder, g.env, g.secret)).collect();
    assert_eq!(g, ["/API_KEY={STAGE}_API_KEY", "web/API_KEY={STAGE}_WEB_API_KEY"]);
    assert!(f.notes.iter().any(|n| n.starts_with("OLD:")) && !format!("{f:?}").contains("k3y"));
    let e = example("# app\nAPI_KEY=changeme-please\nexport DB_URL=\n", "web");
    assert_eq!(e.gives.len(), 2);
    assert!(!format!("{e:?}").contains("changeme"));
}

#[test]
fn env_files_with_values_are_not_opened() {
    for n in [".env", ".env.local", "prod.env", ".env.production", ".envrc"] {
        assert!(holds_values(n), "{n}");
    }
    for n in [".env.example", "env.sample", ".env.local.example", "pull-env.sh"] {
        assert!(!holds_values(n), "{n}");
    }
    let dir = std::env::temp_dir().join(format!("gm-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".env"), "A_KEY=secret\n").unwrap();
    let e = read(&dir, &dir.join(".env")).unwrap_err().to_string();
    assert!(e.contains("doesn't open it"), "{e}");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join(".env"), dir.join("pull.sh")).unwrap();
        assert!(read(&dir, &dir.join("pull.sh")).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}
