//! Tables, routes, units, packages and variables, found in small checkouts.

use super::*;

/// A checkout with these files, indexed; removed at the end of the test.
struct Repo(std::path::PathBuf, CodeIndex);

impl Repo {
    fn new(files: &[(&str, &str)]) -> Repo {
        let t = std::env::temp_dir().join(format!("gm-entity-{}", uuid::Uuid::new_v4()));
        for (p, text) in files {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        Repo(t, idx)
    }

    /// `path:line`, with `=` for a definition.
    fn at(&self, anchor: &str) -> Vec<String> {
        let f = Entity::parse(anchor).unwrap().find(&self.0, &self.1);
        f.at.iter().map(|a| format!("{}:{}{}", a.path, a.line, if a.defines { "=" } else { "" })).collect()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn finds_a_table_where_its_made_and_used() {
    let r = Repo::new(&[
        (
            "db/001.sql",
            "CREATE TABLE IF NOT EXISTS public.loans (\n  id int,\n  day date\n);\nCREATE TABLE loans_old (id int);\n",
        ),
        ("db/002.sql", "alter table loans add column late bool;\n"),
        (
            "src/due.py",
            "def due(db):\n    return db.run('select * from loans where day < now()')\n\n\ndef lost(db):\n    # update loans when told\n    pass\n",
        ),
        ("src/names.py", "from loans import x\n"),
        ("src/models.py", "class Loan(Base):\n    __tablename__ = 'loans'\n    day = Column(Date)\n"),
        (
            "src/api.py",
            "from src.models import Loan\n\n\ndef late():\n    return Loan.day\n\n\ndef other():\n    return 1\n",
        ),
    ]);
    let at = r.at("table:loans");
    for want in ["db/001.sql:1=", "db/002.sql:1=", "src/due.py:2", "src/models.py:2=", "src/api.py:5"] {
        assert!(at.contains(&want.to_string()), "{want} in {at:?}");
    }
    assert!(!at.iter().any(|a| a.starts_with("src/names.py") || a == "src/due.py:6"), "{at:?}");
    let e = Entity::parse("table:loans").unwrap();
    let f = e.find(&r.0, &r.1);
    let def = f.definition.as_deref().unwrap();
    assert!(def.contains("day date") && def.contains("late bool") && !def.contains("loans_old"), "{def}");
    let why = |rel: &str, touched: &[&str]| f.why(&e, rel, &touched.iter().map(|t| t.to_string()).collect::<Vec<_>>());
    assert_eq!(why("src/due.py", &["due"]).unwrap(), "this code uses the table `loans` (line 2)");
    assert_eq!(why("src/due.py", &["lost"]), None);
    assert_eq!(why("src/api.py", &["late"]).unwrap(), "this code uses the table `loans`, through `Loan` (line 5)");
    assert_eq!(why("src/api.py", &["other"]), None);
    assert!(r.at("table:loan").is_empty());
    assert_eq!(Entity::parse("table:loan").unwrap().like(&r.0, &r.1), ["loans", "loans_old"]);
}

#[test]
fn finds_the_model_a_framework_names_the_table_after() {
    let r = Repo::new(&[
        (
            "db/schema.rb",
            "  create_table \"categories\", force: :cascade do |t|\n    t.string \"name\", default: -> { \"x()\" }\n    t.bigint \"parent\"\n  end\n\n  create_table \"tags\" do |t|\n  end\n",
        ),
        ("app/models/category.rb", "class Category < ApplicationRecord\n  def top\n    1\n  end\nend\n"),
        ("shop/models.py", "class Order(models.Model):\n    day = 1\n"),
    ]);
    let e = Entity::parse("table:categories").unwrap().find(&r.0, &r.1);
    assert!(e.at.iter().any(|a| a.path == "app/models/category.rb" && a.defines), "{e:?}");
    let def = e.definition.unwrap();
    assert!(def.contains("parent") && !def.contains("tags"), "{def}");
    assert_eq!(r.at("table:shop_order"), ["shop/models.py:1="]);
}

#[test]
fn finds_routes_units_packages_and_variables() {
    let r = Repo::new(&[
        ("api/package.json", r#"{"name":"api","dependencies":{"express":"5","@books/ui":"1"}}"#),
        ("api/Dockerfile", "FROM node\n"),
        (
            "api/server.ts",
            "import express from 'express'\nimport { a } from './express'\nconst app = express()\napp.post('/api/loans/:id', (q, r) => r.send(process.env.SMTP_HOST))\n",
        ),
        (
            "jobs/mail.py",
            "import yaml\nimport requests.api\nHOST = os.environ['SMTP_HOST']\n# SMTP_HOST is the mail server\n",
        ),
        ("jobs/requirements.txt", "requests==2.31\nPyYAML>=6\n"),
    ]);
    assert_eq!(r.at("route:POST /api/loans/{loan}"), ["api/server.ts:4="]);
    assert_eq!(r.at("route:/api/loans/:id"), ["api/server.ts:4="]);
    assert!(r.at("route:GET /api/loans/:id").is_empty());
    assert_eq!(r.at("dep:express"), ["api/package.json:1=", "api/server.ts:1"]);
    assert_eq!(r.at("dep:requests"), ["jobs/mail.py:2", "jobs/requirements.txt:1="]);
    assert_eq!(r.at("dep:PyYAML"), ["jobs/mail.py:1", "jobs/requirements.txt:2="]);
    assert!(r.at("dep:os").is_empty());
    assert_eq!(r.at("env:SMTP_HOST"), ["api/server.ts:4", "jobs/mail.py:3"]);
    let unit = Entity::parse("unit:api").unwrap();
    let f = unit.find(&r.0, &r.1);
    assert_eq!(f.why(&unit, "api/server.ts", &[]).unwrap(), "this file is in the unit `api`, in `api/`");
    assert_eq!(f.why(&unit, "jobs/mail.py", &[]), None);
}
