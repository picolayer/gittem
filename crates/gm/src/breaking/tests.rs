//! Tests for what counts as a breaking change to a contract, and who it breaks.

use std::path::PathBuf;

use super::*;
use crate::checks::{CheckReport, Mode};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

impl Repo {
    fn new(name: &str, files: &[(&str, &str)]) -> Repo {
        let dir = std::env::temp_dir().join(format!("gm-breaking-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let r = Repo(dir.canonicalize().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.email", "t@example.com"]);
        r.git(&["config", "user.name", "T"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        files.iter().for_each(|(p, t)| r.write(p, t));
        r.commit("feat: start");
        r.git(&["checkout", "-q", "-b", "work"]);
        r
    }
    fn git(&self, args: &[&str]) {
        git::run(&self.0, args).unwrap();
    }
    fn write(&self, path: &str, text: &str) {
        let p = self.0.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
    fn check(&self) -> CheckReport {
        crate::checks::run(&self.0, Mode::Change, Some("main")).unwrap()
    }
}

/// `level name what`, for one file that went from `a` to `b`.
fn of(path: &str, a: &str, b: &str) -> Vec<String> {
    several(&[(path, a)], &[(path, b)])
}

fn several(a: &[(&str, &str)], b: &[(&str, &str)]) -> Vec<String> {
    let texts = |v: &[(&str, &str)]| v.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect::<Texts>();
    let (before, after) = (texts(a), texts(b));
    let files: Vec<String> =
        before.keys().chain(after.keys()).cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let mut out = Found::default();
    documents(&files, &before, &after, &mut out);
    graphs(&files, &before, &after, &mut out);
    protos(&files, &before, &after, &mut out);
    assert!(out.notes.is_empty(), "{:?}", out.notes);
    let mut v: Vec<String> = merged(out.changes)
        .iter()
        .map(|c| format!("{} {} {}", if c.level == Level::Breaking { "BREAK" } else { "maybe" }, c.name, c.what))
        .collect();
    v.sort();
    v
}

const SHOP: &str = "openapi: 3.0.3
info: { title: Bookshop, version: '1' }
servers: [{ url: https://shop.example.com/api }]
paths:
  /orders/{id}:
    get:
      operationId: getOrder
      parameters:
        - { name: id, in: path, required: true, schema: { type: string } }
        - { name: lang, in: query, schema: { type: string } }
      responses:
        200:
          description: ok
          content: { application/json: { schema: { $ref: '#/components/schemas/Order' } } }
    delete:
      responses: { '204': { description: gone } }
  /orders:
    post:
      requestBody:
        content: { application/json: { schema: { $ref: '#/components/schemas/NewOrder' } } }
      responses:
        '201':
          description: ok
          content: { application/json: { schema: { $ref: '#/components/schemas/Order' } } }
components:
  schemas:
    Order:
      type: object
      required: [id, state]
      properties:
        id: { type: string }
        total: { type: integer }
        state: { type: string, enum: [open, paid] }
        lines: { type: array, items: { $ref: '#/components/schemas/Line' } }
    Line:
      type: object
      properties: { isbn: { type: string }, parent: { $ref: '#/components/schemas/Line' } }
    NewOrder:
      type: object
      required: [isbn]
      properties:
        isbn: { type: string }
        gift: { type: boolean }
        speed: { type: string, enum: [slow, fast] }
";

fn shop(from: &str, to: &str) -> Vec<String> {
    assert!(SHOP.contains(from), "{from}");
    of("api/openapi.yaml", SHOP, &SHOP.replace(from, to))
}

#[test]
fn openapi_what_a_reader_loses() {
    assert_eq!(shop("        total: { type: integer }\n", ""), ["BREAK Order.total removed from what is sent"]);
    assert_eq!(
        shop("total: { type: integer }", "total: { type: string }"),
        ["BREAK Order.total type changed from integer to string"]
    );
    assert_eq!(
        shop("isbn: { type: string }, parent", "isbn: { type: string, nullable: true }, parent"),
        ["BREAK Line.isbn can now be null"]
    );
    assert_eq!(
        shop("required: [id, state]", "required: [id]"),
        ["BREAK Order.state was always sent and can now be missing"]
    );
    assert_eq!(shop("enum: [open, paid]", "enum: [open, paid, lost]"), ["maybe Order.state can now be `lost`"]);
}

#[test]
fn openapi_what_a_writer_must_change() {
    assert_eq!(shop("required: [isbn]", "required: [isbn, gift]"), ["BREAK NewOrder.gift is now required"]);
    assert_eq!(shop("enum: [slow, fast]", "enum: [slow]"), ["BREAK NewOrder.speed no longer accepts `fast`"]);
    assert_eq!(
        shop("- { name: lang, in: query, schema", "- { name: lang, in: query, required: true, schema"),
        ["BREAK GET /api/orders/{id} query parameter `lang` is now required"]
    );
    // The first limit, or the first list of values, refuses what was taken before.
    let isbn = |to: &str| {
        let to = format!("        isbn: {{ type: string{to} }}\n        gift");
        shop("        isbn: { type: string }\n        gift", &to)
    };
    assert_eq!(
        isbn(", maxLength: 13"),
        ["BREAK NewOrder.isbn `maxLength` is now 13 and had no limit, so values accepted before are refused"]
    );
    assert_eq!(isbn(", enum: [a, b]"), ["BREAK NewOrder.isbn took any value and now accepts only `a`, `b`"]);
    assert!(isbn(", minLength: 0").is_empty());
    assert!(shop("gift: { type: boolean }", "gift: { type: boolean, enum: [true, false] }").is_empty());
    // A file that writes all its limits down at once says it once.
    let many = |to: &str| {
        let fields: String = (0..12).map(|i| format!("        f{i:02}: {{ type: string{to} }}\n")).collect();
        SHOP.replace("        gift: { type: boolean }\n", &fields)
    };
    let all = of("a.yaml", &many(""), &many(", maxLength: 9"));
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].starts_with("BREAK NewOrder.f00 and 11 more request fields got a limit"), "{all:?}");
    // What is only read may get narrower.
    assert!(shop("isbn: { type: string }, parent", "isbn: { type: string, maxLength: 13 }, parent").is_empty());
    assert_eq!(
        shop("        gift: { type: boolean }\n", ""),
        ["maybe NewOrder.gift no longer read: what is sent in it may be ignored"]
    );
}

#[test]
fn openapi_a_response_that_loses_its_body() {
    let spec = |body: &str| {
        format!(
            "openapi: 3.0.0\ninfo: {{ title: Shop }}\npaths:\n  /orders/{{id}}:\n    get:\n      responses:\n        '200': {{ description: ok{body} }}\n"
        )
    };
    let typed =
        spec(", content: { application/json: { schema: { type: object, properties: { id: { type: string } } } } }");
    assert_eq!(of("a.yaml", &typed, &spec("")), ["BREAK GET /orders/{id} the response no longer has a body"]);
    let bare = spec(", content: { application/json: { schema: {} } }");
    assert_eq!(of("a.yaml", &bare, &spec("")), ["maybe GET /orders/{id} the response no longer has a body"]);
}

#[test]
fn openapi_operations() {
    assert_eq!(
        shop("    delete:\n      responses: { '204': { description: gone } }\n", ""),
        ["BREAK DELETE /api/orders/{id} removed"]
    );
    assert_eq!(shop("    delete:", "    put:"), ["BREAK DELETE /api/orders/{id} method changed to PUT"]);
    assert_eq!(
        shop("  /orders/{id}:", "  /beta/orders/{id}:"),
        ["BREAK DELETE /api/orders/{id} removed", "BREAK GET /api/orders/{id} moved to `GET /api/beta/orders/{id}`"]
    );
}

#[test]
fn openapi_what_changes_nothing_for_a_caller() {
    let none: Vec<String> = vec![];
    // Renamed components and path parameters, a prefix moved to the server, wider requests,
    // narrower responses, new fields and operations.
    assert_eq!(of("a.yaml", SHOP, &SHOP.replace("Order'", "Purchase'").replace("    Order:", "    Purchase:")), none);
    assert_eq!(of("a.yaml", SHOP, &SHOP.replace("{id}", "{order}").replace("name: id", "name: order")), none);
    let bare = SHOP.replace(".com/api", ".com").replace("  /orders", "  /api/orders");
    assert_eq!(of("a.yaml", SHOP, &bare), none);
    assert_eq!(shop("enum: [slow, fast]", "enum: [slow, fast, now]"), none);
    assert_eq!(shop("enum: [open, paid]", "enum: [open]"), none);
    assert_eq!(shop("required: [isbn]", "required: []"), none);
    assert_eq!(shop("gift: { type: boolean }", "gift: { type: boolean }\n        note: { type: string }"), none);
    // `null` spelled the way 3.1 does, and one reference wrapped.
    let old = SHOP.replace("total: { type: integer }", "total: { type: integer, nullable: true }");
    let new = SHOP.replace("total: { type: integer }", "total: { anyOf: [{ type: integer }, { type: 'null' }] }");
    assert_eq!(of("a.yaml", &old, &new), none);
    // The same in JSON, moved to another folder.
    assert_eq!(several(&[("a/shop.yaml", SHOP)], &[("b/shop.yaml", SHOP)]), none);
}

#[test]
fn an_api_that_says_it_can_change_is_never_a_break() {
    let old = SHOP.replace("  /orders", "  /v1beta1/orders");
    let new = old.replace("        total: { type: integer }\n", "");
    assert_eq!(of("a.yaml", &old, &new), ["maybe Order.total removed from what is sent"]);
}

#[test]
fn json_schema_and_events() {
    let schema = |body: &str| {
        format!("{{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"object\",{body}}}")
    };
    let old = schema(r#""properties":{"id":{"type":"string"},"at":{"type":"string"}},"required":["id"]"#);
    let new = schema(r#""properties":{"id":{"type":"string"},"by":{"type":"string"}},"required":["id","by"]"#);
    // A setting nobody reads any more may be ignored; an event's readers miss it.
    let config = of("config.schema.json", &old, &new);
    assert_eq!(config[0], "BREAK by is new and required");
    assert!(config[1].starts_with("maybe at no longer read"), "{config:?}");
    let event = of("events/order-paid.schema.json", &old, &new);
    assert!(event.iter().any(|c| c.starts_with("BREAK at removed from what is sent")), "{event:?}");
    // A file that only names the schema it follows is no contract.
    let follows = "{\"$schema\":\"https://json.schemastore.org/tsconfig\",\"a\":1}";
    assert!(of("tsconfig.json", follows, "{}").is_empty());

    let asyncapi = "asyncapi: 2.6.0\nchannels:\n  order.paid:\n    publish:\n      message: { name: OrderPaid, payload: { type: object, properties: { id: { type: string }, at: { type: string } } } }\n";
    assert_eq!(
        of("asyncapi.yaml", asyncapi, &asyncapi.replace(", at: { type: string }", "")),
        ["BREAK OrderPaid.at removed from what is sent"]
    );
    assert_eq!(
        of("asyncapi.yaml", asyncapi, &asyncapi.replace("order.paid", "orders.paid")),
        ["BREAK channel order.paid removed"]
    );
}

const LIBRARY: &str = r#"
"""The library."""
type Query { book(id: ID!): Book  books(first: Int = 10): [Book!]! }
type Book implements Node @key(fields: "id") { id: ID! title: String! pages: Int  genre: Genre old: String @deprecated(reason: "gone") }
interface Node { id: ID! }
enum Genre { NOVEL POETRY }
enum Sort { TITLE YEAR }
input Filter { sort: Sort  year: Int = 1.5 }
union Found = Book | Shelf
type Shelf { id: ID! find(filter: Filter): Found }
"#;

#[test]
fn graphql_types_fields_and_arguments() {
    let lib = |from: &str, to: &str| {
        assert!(LIBRARY.contains(from), "{from}");
        of("schema.graphql", LIBRARY, &LIBRARY.replace(from, to))
    };
    let none: Vec<String> = vec![];
    assert_eq!(lib("pages: Int ", ""), ["BREAK Book.pages removed"]);
    assert_eq!(lib("title: String!", "title: String"), ["BREAK Book.title type changed from `String!` to `String`"]);
    assert_eq!(lib("pages: Int", "pages: Int!"), none);
    assert_eq!(lib("first: Int = 10", "first: Int! = 10"), none);
    assert_eq!(lib("first: Int = 10", "first: Int!"), ["BREAK Query.books(first:) type changed from `Int` to `Int!`"]);
    // Required with a default, then without; and a default that makes a required field optional.
    let first = LIBRARY.replace("first: Int = 10", "first: Int! = 10").replace("year: Int = 1.5", "year: Int! = 1");
    assert_eq!(
        of("s.graphql", &first, &first.replace("first: Int! = 10", "first: Int!")),
        ["BREAK Query.books(first:) lost its default and is now required"]
    );
    assert_eq!(
        of("s.graphql", &first, &first.replace("year: Int! = 1", "year: Int!")),
        ["BREAK Filter.year lost its default and is now required"]
    );
    assert_eq!(lib("year: Int = 1.5", "year: Int! = 1"), none);
    assert_eq!(lib("book(id: ID!)", "book(id: ID!, lang: String!)"), ["BREAK Query.book new required argument `lang`"]);
    assert_eq!(lib("book(id: ID!)", "book(id: ID!, lang: String)"), none);
    assert_eq!(lib("sort: Sort ", "sort: Sort by: String! "), ["BREAK Filter.by new required field"]);
    assert_eq!(lib("TITLE YEAR", "TITLE"), ["BREAK Sort.YEAR enum value removed"]);
    // No query can send a genre.
    assert_eq!(lib("NOVEL POETRY", "NOVEL"), ["maybe Genre.POETRY enum value removed"]);
    assert_eq!(lib("Book | Shelf", "Book"), ["BREAK Found `Shelf` removed from the union"]);
    assert_eq!(lib("old: String @deprecated(reason: \"gone\")", ""), ["BREAK Book.old removed (it was deprecated)"]);
}

#[test]
fn graphql_moves_between_files_and_reads_queries() {
    let split = LIBRARY.replace("type Shelf { id: ID! find(filter: Filter): Found }", "");
    let shelf = "extend type Query { shelf: Shelf }\ntype Shelf { id: ID! find(filter: Filter): Found }";
    assert!(several(&[("a.graphql", LIBRARY)], &[("a.graphql", &split), ("b.graphql", shelf)]).is_empty());
    // A query document isn't a schema.
    assert!(graphql::schema("query Q { book { id } }").is_none());
    let types = graphql::schema(LIBRARY).unwrap();
    let wanted = [("Book".to_string(), "title".to_string())].into();
    let q = "query Q($id: ID!) {\n  it: book(id: $id) @live {\n    ...on Node { id }\n    title\n  }\n}\nfragment F on Shelf { title }";
    assert_eq!(graphql::selects(q, &types, &wanted), [(("Book".to_string(), "title".to_string()), 4)]);
}

const LOANS: &str = r#"syntax = "proto3";
package library.v1;
import "google/protobuf/timestamp.proto";
option go_package = "example.com/library/v1;library";
/* a loan */
message Loan {
  reserved 9, 12 to 14; reserved "gone";
  string id = 1;
  int32 days = 2 [deprecated = true];
  repeated string isbn = 3;
  oneof who { string member = 4; Guest guest = 5; }
  map<string, string> labels = 6;
  .library.v1.State state = 7;
  message Guest { string name = 1; }
}
enum State { option allow_alias = true; STATE_UNSPECIFIED = 0; OUT = 1; BACK = 2; }
service Loans {
  rpc Get(GetRequest) returns (Loan) { option (google.api.http) = { get: "/v1/loans/{id}" }; }
  rpc Watch(GetRequest) returns (stream Loan);
}
message GetRequest { string id = 1; }
"#;

#[test]
fn protobuf_by_the_wire() {
    let loan = |from: &str, to: &str| {
        assert!(LOANS.contains(from), "{from}");
        of("loans.proto", LOANS, &LOANS.replace(from, to))
    };
    let none: Vec<String> = vec![];
    assert_eq!(loan("  repeated string isbn = 3;\n", ""), ["BREAK Loan.isbn removed, and its number 3 isn't reserved"]);
    assert_eq!(
        loan("  repeated string isbn = 3;\n", "  reserved 3;\n"),
        ["maybe Loan.isbn removed, with its number 3 reserved: readers get the default from now on"]
    );
    assert_eq!(
        loan("string id = 1;\n  int32", "bool late = 1;\n  int32"),
        ["BREAK Loan.id number 1 is now `late`, of type bool instead of string"]
    );
    assert_eq!(loan("int32 days = 2", "int32 days = 8"), ["BREAK Loan.days number changed from 2 to 8"]);
    // A field put in the middle, with the rest moved along; two that swapped; one taken out.
    let order = |fields: &str| format!("syntax = \"proto3\"; package shop.v1; message Order {{ {fields} }}");
    let old = order("string id = 1; string customer = 2; string note = 3;");
    let shop = |fields: &str| of("shop.proto", &old, &order(fields));
    assert_eq!(
        shop("string id = 1; string sku = 2; string customer = 3; string note = 4;"),
        [
            "BREAK Order.customer number changed from 2 to 3, and 2 is now `sku`",
            "BREAK Order.note number changed from 3 to 4, and 3 is now `customer`"
        ]
    );
    assert_eq!(
        shop("string id = 1; string note = 2; string customer = 3;"),
        [
            "BREAK Order.customer number changed from 2 to 3, and 2 is now `note`",
            "BREAK Order.note number changed from 3 to 2, and 3 is now `customer`"
        ]
    );
    assert_eq!(
        shop("string id = 1; string note = 2;"),
        [
            "BREAK Order.customer removed, and its number 2 is now `note`, which was 3",
            "BREAK Order.note number changed from 3 to 2"
        ]
    );
    assert_eq!(
        shop("string id = 1; string buyer = 2; string note = 3;"),
        ["maybe Order.customer renamed to `buyer`: the same bytes, but another name in JSON and in code"]
    );
    assert_eq!(loan("int32 days", "string days"), ["BREAK Loan.days type changed from int32 to string"]);
    assert_eq!(loan("int32 days", "int64 days"), ["maybe Loan.days type changed from int32 to int64"]);
    assert_eq!(loan("repeated string isbn", "string isbn"), ["BREAK Loan.isbn is no longer repeated"]);
    assert_eq!(loan(".library.v1.State", "State"), none);
    assert_eq!(loan("BACK = 2;", ""), ["BREAK State.BACK value removed, and its number 2 isn't reserved"]);
    assert_eq!(loan("  rpc Watch(GetRequest) returns (stream Loan);\n", ""), ["BREAK Loans.Watch call removed"]);
    assert_eq!(loan("returns (stream Loan)", "returns (Loan)"), ["BREAK Loans.Watch streams differently"]);
    assert_eq!(
        loan("message GetRequest { string id = 1; }", "message GetRequest { string id = 1; bool all = 2; }"),
        none
    );
    // A message that moved to another file of the package.
    let rest = LOANS.replace("message GetRequest { string id = 1; }", "");
    let moved = "syntax = \"proto3\"; package library.v1; message GetRequest { string id = 1; }";
    assert_eq!(several(&[("loans.proto", LOANS)], &[("loans.proto", &rest), ("req.proto", moved)]), none);
    // An alpha version may change.
    let alpha = LOANS.replace("library.v1", "library.v1alpha1");
    assert!(of("l.proto", &alpha, &alpha.replace("int32 days", "string days"))[0].starts_with("maybe"));
}

#[test]
fn a_renamed_message_with_the_same_bytes_is_not_a_break() {
    let old = "syntax = \"proto3\"; package shop.v1; message Basket { DoublePrice price = 1; } message DoublePrice { double value = 1; }";
    let same =
        old.replace("DoublePrice", "Price").replace("double value", "double amount").replace(" price =", " cost =");
    assert!(of("s.proto", old, &same).iter().all(|c| c.starts_with("maybe")), "{:?}", of("s.proto", old, &same));
    let other = same.replace("double amount = 1", "string amount = 1");
    assert_eq!(
        of("s.proto", old, &other)[0],
        "BREAK Basket.price number 1 is now `cost`, of type Price instead of DoublePrice"
    );
}

#[test]
fn callers_of_a_path_are_named_for_its_fields() {
    let shop = |book: &str, new: &str| {
        format!(
            "openapi: 3.0.3\ninfo: {{ title: Shop, version: '1' }}\npaths:\n  /books:\n    get:\n      responses:\n        '200': {{ description: ok, content: {{ application/json: {{ schema: {{ $ref: '#/components/schemas/Book' }} }} }} }}\n    post:\n      requestBody: {{ content: {{ application/json: {{ schema: {{ $ref: '#/components/schemas/NewBook' }} }} }} }}\n      responses: {{ '201': {{ description: made }} }}\ncomponents:\n  schemas:\n    Book: {{ type: object, properties: {{ {book}id: {{ type: integer }} }} }}\n    NewBook: {{ type: object, required: [{new}], properties: {{ title: {{ type: string }}, shelf: {{ type: string }} }} }}\n"
        )
    };
    let r = Repo::new(
        "callers",
        &[
            ("api.yaml", &shop("title: { type: string }, ", "title")),
            ("web/show.ts", "const b = await (await fetch('/books')).json()\nprint(b.title)\n"),
            ("web/add.ts", "fetch('/books', { method: 'POST', body })\n"),
            ("web/add_shelf.ts", "fetch('/books', { method: 'POST', body: { shelf } })\n"),
        ],
    );
    r.write("api.yaml", &shop("", "title, shelf"));
    let rep = r.check();
    let of = |name: &str| {
        let c = rep.contracts.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("{:?}", rep.contracts));
        c.users.iter().map(|u| format!("{}:{}", u.path, u.line)).collect::<Vec<_>>()
    };
    assert_eq!(of("Book.title"), ["web/show.ts:2"]);
    assert_eq!(of("NewBook.shelf"), ["web/add.ts:1"]);
    // They may send it another way: a warning.
    assert_eq!(rep.checks[0].def.severity, "warn");
}

const API: &str = "from fastapi import APIRouter\nrouter = APIRouter(prefix=\"/api/loans\")\n@router.get(\"/{id}\")\ndef show(id): ...\n@router.delete(\"/{id}\")\ndef drop(id): ...\n";

#[test]
fn a_removed_route_names_its_callers_here_and_in_flight() {
    let r = Repo::new(
        "route",
        &[
            ("api/loans.py", API),
            (
                "web/loans.ts",
                "export const drop = (id: string) =>\n  fetch(`/api/loans/${id}`, { method: 'DELETE' })\n",
            ),
            ("docs/loans.md", "DELETE `/api/loans/1`\n"),
        ],
    );
    let tree = r.0.with_extension("other");
    r.git(&["worktree", "add", "-q", "-b", "returns", tree.to_str().unwrap(), "main"]);
    std::fs::write(tree.join("returns.ts"), "// back\nawait fetch(`/api/loans/${id}`, { method: 'delete' })\n")
        .unwrap();
    r.write("api/loans.py", &API.replace("@router.delete(\"/{id}\")\ndef drop(id): ...\n", ""));
    let rep = r.check();
    std::fs::remove_dir_all(&tree).ok();
    let c = &rep.checks[0];
    assert_eq!((c.def.id.as_str(), c.def.severity.as_str(), c.status.as_str()), (check::ID, "error", "fail"));
    let m = &c.violations[0].message;
    assert!(m.contains("`DELETE /api/loans/{}` removed: used by web/loans.ts:2; used by unmerged work in worktree `returns` (returns.ts:2)"), "{m}");
    assert_eq!(rep.ok, Some(false));
    // The method moved with its caller: nobody is left, so it only warns.
    r.write("web/loans.ts", "export const show = (id: string) => fetch(`/api/loans/${id}`)\n");
    let rep = r.check();
    assert_eq!(rep.checks[0].def.severity, "warn", "{:?}", rep.checks[0].violations);
}

#[test]
fn a_route_that_moved_under_a_mount_is_still_served() {
    let app = "import express from 'express'\nimport items from './items'\nconst app = express()\n";
    let r = Repo::new(
        "mount",
        &[
            ("src/app.ts", &format!("{app}app.get('/shop/items', list)\n")),
            ("src/items.ts", "import { Router } from 'express'\nconst r = Router()\nexport default r\n"),
        ],
    );
    r.write("src/app.ts", &format!("{app}app.use('/shop', items)\n"));
    r.write(
        "src/items.ts",
        "import { Router } from 'express'\nconst r = Router()\nr.get('/items', list)\nexport default r\n",
    );
    let rep = r.check();
    assert!(rep.contracts.is_empty(), "{:?}", rep.contracts);
}

#[test]
fn a_break_that_is_meant_stays_quiet_and_a_new_one_does_not() {
    let r = Repo::new("meant", &[("loans.proto", LOANS)]);
    let first = LOANS.replace("int32 days = 2 [deprecated = true];", "");
    r.write("loans.proto", &first);
    assert_eq!(r.check().summary.failed, 1);
    // Recorded before there is a commit.
    let said = record(&r.0, Some("main")).unwrap();
    assert!(said.contains("1 break recorded"), "{said}");
    let rep = r.check();
    assert_eq!((rep.summary.failed, rep.contracts[0].accepted.is_some()), (0, true));
    // Said by the commit instead.
    std::fs::remove_dir_all(r.0.join(".gittem")).unwrap();
    r.commit("feat(loans)!: drop days");
    let rep = r.check();
    assert!(rep.contracts[0].accepted.as_ref().unwrap().starts_with("commit "), "{:?}", rep.contracts);
    // The next break in the same file wasn't meant by that commit.
    r.write("loans.proto", &first.replace("  repeated string isbn = 3;\n", ""));
    let rep = r.check();
    assert_eq!(rep.checks[0].violation_count, 1);
    assert!(rep.checks[0].violations[0].message.contains("Loan.isbn"), "{:?}", rep.checks[0].violations);
}

#[test]
fn queries_and_calls_are_users_and_the_check_can_be_set() {
    let r = Repo::new(
        "uses",
        &[
            ("schema.graphql", LIBRARY),
            ("web/book.graphql", "query Book {\n  book(id: 1) {\n    pages\n  }\n}\n"),
            (
                "web/shelf.ts",
                "const q = gql`\n  query Shelf {\n    books { id ${more} pages }\n  }\n`\nconst pages = 3\n",
            ),
            ("loans.proto", LOANS),
            ("loans.go", "package main\nfunc f(c pb.LoansClient) { c.Watch(ctx, nil) }\n"),
        ],
    );
    r.write("schema.graphql", &LIBRARY.replace("pages: Int ", ""));
    r.write("loans.proto", &LOANS.replace("  rpc Watch(GetRequest) returns (stream Loan);\n", ""));
    let rep = r.check();
    let users: Vec<String> =
        rep.contracts.iter().flat_map(|c| c.users.iter().map(|u| format!("{}:{}", u.path, u.line))).collect();
    assert_eq!(users, ["web/book.graphql:3", "web/shelf.ts:3", "loans.go:2"], "{:?}", rep.contracts);
    r.write(
        ".gittem/checks.yaml",
        "checks:\n  - id: contracts\n    description: Contracts hold\n    kind: contract_breaks\n    severity: warn\n    except: ['*.proto']\n",
    );
    let rep = r.check();
    assert_eq!(rep.checks.len(), 1);
    assert_eq!((rep.checks[0].def.id.as_str(), rep.checks[0].violation_count, rep.ok), ("contracts", 1, Some(true)));
    r.write(
        ".gittem/checks.yaml",
        "checks:\n  - id: contracts\n    description: Contracts hold\n    kind: contract_breaks\n    enabled: false\n",
    );
    assert_eq!(r.check().summary.failed, 0);
}

#[test]
fn commits_that_say_they_break() {
    assert!(accepted::says_so("feat(api)!: drop v1"));
    assert!(accepted::says_so("refactor: names\n\nBREAKING CHANGE: `total` is `amount`"));
    assert!(!accepted::says_so("fix: stop breaking change: things!"));
    assert!(!accepted::says_so("Hello world!: nice"));
}

#[test]
fn a_private_contract_is_only_unclear() {
    assert!(private("api/openapi/_private_ui.yaml") && !private("api/openapi/privateers.yaml"));
    let r = Repo::new("private", &[("api/_private_ui.yaml", SHOP)]);
    r.write("api/_private_ui.yaml", &SHOP.replace("        total: { type: integer }\n", ""));
    let rep = r.check();
    assert_eq!((rep.contracts[0].level, rep.summary.failed), (Level::Unclear, 0));

    // The same break in a public file is named there.
    let both = [("api/_private_ui.yaml", SHOP), ("api/public.yaml", SHOP)];
    let r = Repo::new("private-and-public", &both);
    for (p, _) in both {
        r.write(p, &SHOP.replace("        total: { type: integer }\n", ""));
    }
    let c = &r.check().contracts[0];
    assert_eq!((c.level, c.path.as_str()), (Level::Breaking, "api/public.yaml"));
}

#[test]
fn an_operation_can_say_it_is_not_stable() {
    let alpha =
        |s: &str, op: &str| s.replace(&format!("    {op}:\n"), &format!("    {op}:\n      x-shop-state: Alpha\n"));
    let without = |s: &str| s.replace("        total: { type: integer }\n", "");
    let one = alpha(SHOP, "get");
    // The stable operation still sends it.
    assert_eq!(of("a.yaml", &one, &without(&one)), ["BREAK Order.total removed from what is sent"]);
    let both = alpha(&one, "post");
    assert_eq!(of("a.yaml", &both, &without(&both)), ["maybe Order.total removed from what is sent"]);
}
