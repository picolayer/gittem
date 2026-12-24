//! Reading migrations in every shape, and telling a fork from heads that are meant.

use super::*;

fn alembic(path: &str, text: &str) -> Migration {
    parse::alembic(path, text, "db").unwrap()
}

fn rev(id: &str, down: &str) -> Migration {
    alembic(&format!("db/versions/{id}.py"), &format!("revision = '{id}'\ndown_revision = {down}\n"))
}

fn refs(v: &[Migration]) -> Vec<&Migration> {
    v.iter().collect()
}

fn dj(app: &str, name: &str, deps: &str) -> Migration {
    let text = format!(
        "from django.db import migrations\n\n\nclass Migration(migrations.Migration):\n\n    dependencies = [{deps}]\n"
    );
    parse::django(&format!("{app}/migrations/{name}.py"), &text).unwrap()
}

fn sql(name: &str, tool: Sql) -> Migration {
    parse::sql(&format!("db/migrations/{name}"), tool).unwrap()
}

#[test]
fn reads_alembic_in_every_shape() {
    let m = alembic(
        "db/versions/c3.py",
        "\"\"\"add shelf\n\nRevises: b2\n\"\"\"\nrevision: str = \"c3\"\ndown_revision: Union[str, None] = \"b2\"\nbranch_labels: Union[str, Sequence[str], None] = None\n",
    );
    assert_eq!((m.id.as_str(), m.after[0].1.as_str(), m.labelled), ("c3", "b2", false));
    let m = alembic(
        "db/versions/m.py",
        "revision = 'm'\ndown_revision = (\n    'a',  # the shelf\n    \"b\",\n)\nbranch_labels = ('expand',)\n",
    );
    assert_eq!(m.after.iter().map(|a| a.1.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert!(m.labelled);
    assert!(alembic("db/versions/r.py", "revision = 'r'\ndown_revision = None\n").after.is_empty());
    // A parent that's worked out when it runs isn't guessed.
    assert!(parse::alembic("db/versions/x.py", "revision = 'x'\ndown_revision = latest()\n", "db").is_none());
    assert!(parse::alembic("db/versions/x.py", "revision = 'x'\ndown_revision = (latest(), 'a')\n", "db").is_none());
}

#[test]
fn two_revisions_on_one_parent_are_a_fork_for_both() {
    let base = [rev("a1", "None"), rev("b2", "'a1'")];
    let (x, y) = ([rev("c3", "'b2'"), rev("c4", "'c3'")], [rev("d3", "'b2'"), rev("d4", "'d3'")]);
    let f = between(&refs(&x), &refs(&y), &base);
    assert_eq!(f.len(), 1, "{f:?}");
    let (a, b) = &f[0];
    assert_eq!((a.parent.as_str(), a.kind), ("b2", "parent"));
    assert_eq!(a.fix, "in `db/versions/c3.py`, set `down_revision = \"d4\"` (it is `\"b2\"`)");
    assert_eq!(b.fix, "in `db/versions/d3.py`, set `down_revision = \"c4\"` (it is `\"b2\"`)");
    // Once one is in, the other is behind the base, and stays so after a rebase until it's moved.
    let merged: Vec<Migration> = base.iter().chain(&y).cloned().collect();
    assert_eq!(after_base(&refs(&x), &merged)[0].fix, a.fix);
    assert!(between(&refs(&x), &refs(&y), &merged).is_empty());
    let moved = [rev("c3", "'d4'"), rev("c4", "'c3'")];
    assert!(after_base(&refs(&moved), &merged).is_empty());
    // A third change is compared with the first on the parent the base now has a child of: the
    // base says it already.
    let third = [rev("e3", "'b2'")];
    assert!(between(&refs(&x), &refs(&third), &merged).is_empty());
}

#[test]
fn many_heads_on_purpose_are_not_forks() {
    let base = [rev("a1", "None"), rev("b2", "'a1'")];
    // Different parents, a stack, and the same revision on two branches.
    let on_other = [rev("z1", "'other'")];
    let one = [rev("c3", "'b2'")];
    let stacked = [rev("c3", "'b2'"), rev("c4", "'c3'")];
    assert!(between(&refs(&one), &refs(&on_other), &base).is_empty());
    assert!(between(&refs(&one), &refs(&stacked), &base).is_empty());
    assert!(between(&refs(&one), &refs(&one), &base).is_empty());
    // Two that go on from the shared part of a stack do fork.
    let other = [rev("c3", "'b2'"), rev("d4", "'c3'")];
    assert_eq!(between(&refs(&stacked), &refs(&other), &base).len(), 1);
    // A labelled branch, started on purpose.
    let label = alembic("db/versions/l1.py", "revision = 'l1'\ndown_revision = 'b2'\nbranch_labels = ('contract',)\n");
    assert!(between(&refs(&one), &[&label], &base).is_empty());
    let merged = [rev("a1", "None"), rev("b2", "'a1'"), rev("d3", "'b2'")];
    assert!(after_base(&[&label], &merged).is_empty());
    // A change that joins the heads itself.
    let joined = [rev("c3", "'b2'"), rev("m", "('c3', 'd3')")];
    assert!(after_base(&refs(&joined), &merged).is_empty());
    // A history with an unjoined fork already takes another; a joined one is healthy.
    let forked = [rev("a1", "None"), rev("b2", "'a1'"), rev("b3", "'a1'")];
    assert!(after_base(&[&rev("b4", "'a1'")], &forked).is_empty());
    let healed = [rev("a1", "None"), rev("b2", "'a1'"), rev("b3", "'a1'"), rev("m", "('b2', 'b3')")];
    assert_eq!(after_base(&[&rev("b4", "'a1'")], &healed).len(), 1);
}

#[test]
fn a_merge_revision_moves_one_of_its_parents() {
    let base = [rev("a1", "None"), rev("b2", "'a1'"), rev("b3", "'a1'")];
    let (x, y) = ([rev("m", "('b2', 'b3')")], [rev("c3", "'b2'")]);
    let f = between(&refs(&x), &refs(&y), &base);
    assert_eq!(f[0].0.fix, "in `db/versions/m.py`, replace `b2` with `c3` in `down_revision`");
    assert_eq!(f[0].1.fix, "in `db/versions/c3.py`, set `down_revision = \"m\"` (it is `\"b2\"`)");
}

#[test]
fn django_leaves_of_one_app() {
    let base = [dj("shop", "0001_initial", ""), dj("shop", "0002_price", "('shop', '0001_initial')")];
    let x = [dj("shop", "0003_isbn", "('shop', '0002_price'), ('auth', '0001_initial')")];
    let y = [dj("shop", "0003_stock", "('shop', '0002_price')")];
    let f = between(&refs(&x), &refs(&y), &base);
    assert_eq!(
        f[0].0.fix,
        "in `shop/migrations/0003_isbn.py`, depend on `(\"shop\", \"0003_stock\")` instead of `0002_price`, and rename it `0004_isbn.py`"
    );
    // Another app's migration of the same name isn't a parent, and a squash isn't a second leaf.
    let auth = [dj("shop", "0003_owner", "('auth', '0002_price')")];
    assert!(between(&refs(&x), &refs(&auth), &base).is_empty());
    let squash = parse::django(
        "shop/migrations/0001_squashed_0002.py",
        "class Migration(migrations.Migration):\n    replaces = [('shop', '0001_initial'), ('shop', '0002_price')]\n    dependencies = []\n",
    )
    .unwrap();
    assert!(squash.replaces && after_base(&[&squash], &base).is_empty());
    // An app whose label isn't its folder's name.
    let base = [dj("lib/core", "0001_initial", ""), dj("lib/core", "0002_a", "('libcore', '0001_initial')")];
    let late = [dj("lib/core", "0002_b", "('libcore', '0001_initial')")];
    assert_eq!(after_base(&refs(&late), &base).len(), 1);
}

#[test]
fn numbered_sql_files() {
    let p = Sql::Plain;
    let base = [sql("0041_a.up.sql", p), sql("0041_a.down.sql", p)];
    let x = [sql("0042_isbn.up.sql", p), sql("0042_isbn.down.sql", p), sql("0043_more.up.sql", p)];
    let y = [sql("0042_stock.up.sql", p)];
    let f = between(&refs(&x), &refs(&y), &base);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(
        f[0].0.fix,
        "rename `db/migrations/0042_isbn.down.sql` to `0043_isbn.down.sql`, and its other direction with it"
    );
    assert_eq!(f[0].1.fix, "rename `db/migrations/0042_stock.up.sql` to `0044_stock.up.sql`");
    assert_eq!(f[0].0.kind, "number");
    // A folder where a number is used twice doesn't go by numbers.
    let twice = [sql("001_a.sql", p), sql("001_b.sql", p)];
    assert!(after_base(&[&sql("001_c.sql", p)], &twice).is_empty());
    assert_eq!(after_base(&[&sql("001_c.sql", p)], &twice[..1]).len(), 1);
}

#[test]
fn timestamps_only_matter_to_tools_that_wont_go_back() {
    let at = |tool| {
        let base = [sql("20260101090000_a.sql", tool), sql("20260301090000_b.sql", tool)];
        let x = [sql("20260201090000_c.sql", tool)];
        let y = [sql("20260401090000_d.sql", tool)];
        // Two in flight can still land in order: nothing to say until one has passed the other.
        assert!(between(&refs(&x), &refs(&y), &base).is_empty());
        after_base(&refs(&x), &base)
    };
    assert!(at(Sql::Plain).is_empty());
    let f = at(Sql::Goose);
    assert_eq!((f[0].kind, f[0].parent.as_str()), ("late", "20260301090000"));
    assert_eq!(f[0].fix, "rename `db/migrations/20260201090000_c.sql` with a timestamp after `20260301090000`");
    assert_eq!(at(Sql::GolangMigrate).len(), 1);
    // A sequence with a number left free isn't read as a mistake there.
    let gap = [sql("0191_a.sql", Sql::GolangMigrate), sql("0193_b.sql", Sql::GolangMigrate)];
    assert!(after_base(&[&sql("0192_c.sql", Sql::GolangMigrate)], &gap).is_empty());
    let v = |n: &str| sql(n, Sql::Flyway);
    let base = [v("V1_2__a.sql"), v("V1.10__b.sql")];
    assert!(after_base(&[&v("V1.11__c.sql")], &base).is_empty());
    assert_eq!(after_base(&[&v("V1.3__c.sql")], &base)[0].fix, "rename `db/migrations/V1.3__c.sql` to `V1.11__c.sql`");
}

#[test]
fn a_date_in_a_file_name_is_one_timestamp() {
    let p = Sql::Plain;
    let forks = |base: &str, mine: &str| after_base(&[&sql(mine, p)], &[sql("2026-11-02-init.sql", p), sql(base, p)]);
    for (base, mine) in [
        ("2026-12-01-users.sql", "2026-12-20-isbn.sql"),
        ("2026_12_01_users.up.sql", "2026_12_20_isbn.up.sql"),
        ("2026.12.01.users.sql", "2026.12.20.isbn.sql"),
        // Several in one day, and at different times of it.
        ("2026-12-20-users.sql", "2026-12-20-isbn.sql"),
        ("2026_12_20_093000_users.sql", "2026_12_20_093001_isbn.sql"),
        ("2026-12-20T09-30-users.sql", "2026-12-20T09-31-isbn.sql"),
    ] {
        assert!(forks(base, mine).is_empty(), "{base} {mine}: {:?}", forks(base, mine));
    }
    // One moment for two is a clash still, and so is a number that isn't a date.
    let f = forks("2026_12_20_093000_users.sql", "2026_12_20_093000_isbn.sql");
    assert_eq!(f[0].parent, "2026_12_20_093000");
    assert!(f[0].fix.ends_with("with a timestamp after `2026_12_20_093000`"), "{f:?}");
    assert_eq!(after_base(&[&sql("0007-14-c.sql", p)], &[sql("0007-13-a.sql", p)]).len(), 1);
    // These tools read the year as the whole number.
    assert_eq!(after_base(&[&sql("2026_12_20_b.sql", Sql::Goose)], &[sql("2026_12_01_a.sql", Sql::Goose)]).len(), 1);
}

/// A squash deletes the migrations it stands for: what it adds has their place to itself.
#[test]
fn what_a_change_deletes_isnt_in_its_way() {
    let base =
        [dj("shop", "0001_initial", ""), dj("shop", "0002_a", "('shop', '0001_initial'), ('loans', '0001_initial')")];
    let new = dj("shop", "0002_all", "('loans', '0001_initial'), ('shop', '0001_initial')");
    let f = after_base(&[&new], &base);
    assert!(f[0].fix.contains("(\"shop\", \"0002_a\")"), "its own app's label: {f:?}");
    let c = Change { added: vec![new.clone()], removed: [base[1].path.clone()].into(), edited: vec![] };
    assert!(after_base(&[&new], &c.left_of(&base)).is_empty());
}

#[test]
fn a_migration_put_in_the_middle_is_no_fork() {
    let base = [rev("a1", "None"), rev("b2", "'a1'")];
    let new = rev("n9", "'a1'");
    assert_eq!(after_base(&[&new], &base).len(), 1);
    // The change gives `b2` the new one as its parent.
    let c = Change { added: vec![new.clone()], edited: vec![rev("b2", "'n9'")], ..Default::default() };
    assert!(after_base(&[&new], &c.left_of(&base)).is_empty());
}
