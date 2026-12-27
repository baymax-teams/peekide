//! 内置的类型推断：跳到定义与点号后的补全。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

struct R {
    env: TestEnv,
    id: String,
    dir: PathBuf,
    /// 不符合预期的几处，最后一起报告。
    bad: std::sync::Mutex<Vec<String>>,
}
impl Drop for R {
    fn drop(&mut self) {
        let bad = self.bad.lock().unwrap().join("\n");
        assert!(bad.is_empty() || std::thread::panicking(), "\n{bad}");
    }
}
/// 光标的位置用 § 标出。
fn cursor(text: &str) -> (String, usize, usize) {
    let i = text.find('§').unwrap_or_else(|| panic!("no § in {text}"));
    let before = &text[..i];
    let line = before.matches('\n').count();
    let column = before.rsplit('\n').next().unwrap().encode_utf16().count();
    (text.replacen('§', "", 1), line, column)
}

impl R {
    async fn new(files: &[(&str, &str)]) -> Self {
        let env = TestEnv::new().await;
        let dir = env.root_dir().join("p");
        for (f, text) in files {
            let p = native(dir.clone(), f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let p = env.eng.register_project(&dir, vec![]);
        Self { env, id: p.id.clone(), dir, bad: Default::default() }
    }
    fn file(&self, path: &str) -> Value {
        json!({"root": self.dir, "path": path})
    }
    /// 在 `path` 里找到 `at`（含 §），跳转后给出 `文件:那一行的内容`。
    async fn go(&self, path: &str, at: &str) -> String {
        let text = std::fs::read_to_string(native(self.dir.clone(), path)).unwrap();
        let plain = at.replacen('§', "", 1);
        assert_eq!(text.matches(&plain).count(), 1, "{plain:?} in {path}");
        self.go_in(path, &text.replacen(&plain, at, 1)).await
    }
    async fn go_in(&self, path: &str, marked: &str) -> String {
        let (text, line, column) = cursor(marked);
        let l = text.lines().nth(line).unwrap();
        let rest: String = l.chars().skip(column).take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect();
        let v = self.env.ok("search.definition", json!({"project": self.id, "name": rest, "file": self.file(path), "text": text, "line": line, "column": column})).await;
        let v = v.as_array().unwrap();
        let sure = v.len() == 1 || v.len() > 1 && v[0]["score"].as_i64().unwrap() >= v[1]["score"].as_i64().unwrap() + 30;
        let Some(h) = v.first() else { return "nothing".into() };
        let f = h["file"]["path"].as_str().unwrap();
        let target = if f == path { text } else { std::fs::read_to_string(native(self.dir.clone(), f)).unwrap() };
        let name = f.rsplit('/').next().unwrap();
        let line = target.lines().nth(h["line"].as_u64().unwrap() as usize).unwrap().trim().to_string();
        // 列要指在名字上。
        let col = h["column"].as_u64().unwrap() as usize;
        let at: String = String::from_utf16_lossy(&target.lines().nth(h["line"].as_u64().unwrap() as usize).unwrap().encode_utf16().skip(col).take(3).collect::<Vec<_>>());
        assert!(line.contains(&at), "{line}: {col}");
        format!("{}{name}: {line}", if sure { "" } else { "? " })
    }
    async fn check(&self, path: &str, at: &str, want: &str) {
        let got = self.go(path, at).await;
        if got != want {
            self.bad.lock().unwrap().push(format!("{at}\n    want {want}\n    got  {got}"));
        }
    }
    async fn names(&self, path: &str, marked: &str) -> Vec<String> {
        let (text, line, column) = cursor(marked);
        let v = self.env.ok("search.complete", json!({"project": self.id, "file": self.file(path), "text": text, "line": line, "column": column})).await;
        let mut v: Vec<String> = v.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect();
        v.sort();
        v
    }
}

const ORDER: &str = "package shop.model;\n\nimport lombok.Data;\n\n@Data\npublic class Order extends Base {\n    private String id;\n    private int qty;\n    private boolean paid;\n    private Customer customer;\n\n    public int total(int times) {\n        return qty * times;\n    }\n}\n";
const BASE: &str = "package shop.model;\n\npublic abstract class Base {\n    protected long version;\n    public void touch() {}\n}\n";
const CUSTOMER: &str = "package shop.model;\n\npublic class Customer {\n    public String name;\n    public Order lastOrder() { return null; }\n    public static Customer of(String name) { return null; }\n}\n";
const SERVICE: &str = "package shop.service;\n\nimport java.util.*;\nimport shop.model.Order;\n\npublic interface OrderService {\n    Order find(String id);\n    List<Order> list(int page,\n                     int size);\n    void save(Order o);\n}\n";
// 另一个包里的同名类与同名方法，按名字找会混在一起。
const OTHER: &str = "package legacy;\n\npublic class Order {\n    public int total(int times) { return 0; }\n    public void save(Object o) {}\n    public String find(String id) { return id; }\n}\n";
const APP: &str = r#"package shop;

import java.util.*;
import java.util.stream.*;
import shop.model.*;
import shop.model.Order;
import shop.service.OrderService;

public class App {
    private final OrderService orders;
    @Resource private Customer owner;
    enum State { OPEN, CLOSED; State next() { return CLOSED; } }

    App(OrderService orders) { this.orders = orders; }

    void run(String key, Order given) {
        Order one = orders.find(key);
        one.total(2);
        given.touch();
        var two = this.orders.find("x");
        two.getCustomer().lastOrder().setQty(3);
        for (Order each : orders.list(0, 10)) {
            each.getId();
        }
        List<Order> all = orders.list(0, 1);
        all.stream()
            .filter(o -> o.isPaid())
            .sorted()
            .forEach(p -> p.touch());
        all.get(0).version++;
        Customer.of("a").name.length();
        new Order().total(7);
        State.OPEN.next();
        Object raw = given;
        if (raw instanceof Order cast) {
            cast.total(9);
        }
        ((Order) raw).total(8);
        helper(one);
        System.out.println(one);
    }

    private Order helper(Order in) {
        return in;
    }
}
"#;

fn java() -> Vec<(&'static str, &'static str)> {
    vec![("src/shop/model/Order.java", ORDER), ("src/shop/model/Base.java", BASE), ("src/shop/model/Customer.java", CUSTOMER), ("src/shop/service/OrderService.java", SERVICE), ("src/legacy/Order.java", OTHER), ("src/shop/App.java", APP)]
}

#[tokio::test(flavor = "multi_thread")]
async fn java_definitions_follow_types() {
    let r = R::new(&java()).await;
    let f = "src/shop/App.java";
    for (at, want) in [
        ("orders.§find(key)", "OrderService.java: Order find(String id);"),
        ("one.§total(2)", "Order.java: public int total(int times) {"),
        ("given.§touch()", "Base.java: public void touch() {}"),
        ("two.§getCustomer()", "Order.java: private Customer customer;"),
        ("lastOrder().§setQty(3)", "Order.java: private int qty;"),
        ("getCustomer().§lastOrder()", "Customer.java: public Order lastOrder() { return null; }"),
        ("each.§getId()", "Order.java: private String id;"),
        ("o.§isPaid()", "Order.java: private boolean paid;"),
        ("p.§touch()", "Base.java: public void touch() {}"),
        ("get(0).§version", "Base.java: protected long version;"),
        ("of(\"a\").§name", "Customer.java: public String name;"),
        ("Customer.§of(", "Customer.java: public static Customer of(String name) { return null; }"),
        ("new Order().§total(7)", "Order.java: public int total(int times) {"),
        ("State.§OPEN", "App.java: enum State { OPEN, CLOSED; State next() { return CLOSED; } }"),
        ("cast.§total(9)", "Order.java: public int total(int times) {"),
        ("raw).§total(8)", "Order.java: public int total(int times) {"),
        // 不带点号的名字。
        ("§helper(one)", "App.java: private Order helper(Order in) {"),
        ("println(§one)", "App.java: Order one = orders.find(key);"),
        ("return §in;", "App.java: private Order helper(Order in) {"),
        ("private final §OrderService", "OrderService.java: public interface OrderService {"),
        ("run(String key, §Order", "Order.java: public class Order extends Base {"),
    ] {
        r.check(f, at, want).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn java_completion_lists_members() {
    let r = R::new(&java()).await;
    let f = "src/shop/App.java";
    // 正在输入、还没写完的一行。
    let typing = |s: &str| APP.replacen("        helper(one);\n", &format!("        {s}\n"), 1);
    // 别的类看不到私有字段，Lombok 生成的方法要列出来；继承来的也在内。
    let order = ["getCustomer", "getId", "getQty", "isPaid", "setCustomer", "setId", "setPaid", "setQty", "total", "touch", "version"];
    assert_eq!(r.names(f, &typing("one.§")).await, order);
    assert_eq!(r.names(f, &typing("one.to§")).await, order);
    assert_eq!(r.names(f, &typing("orders.list(1, 2).get(0).§")).await, order);
    assert_eq!(r.names(f, &typing("orders.§")).await, ["find", "list", "save"]);
    assert_eq!(r.names(f, &typing("this.§")).await, ["State", "helper", "orders", "owner", "run"]);
    assert_eq!(r.names(f, &typing("State.§")).await, ["CLOSED", "OPEN"]);
    // 推不出来的不乱猜。
    assert!(r.names(f, &typing("System.out.§")).await.is_empty());
    assert!(r.names(f, &typing("§")).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn typescript() {
    let model = "export interface Item {\n  name: string;\n  qty?: number;\n  owner: User | null;\n}\nexport class User {\n  #secret = 1;\n  constructor(readonly id: string, private pass: string) {}\n  static load(id: string): Promise<User> { return null!; }\n  rename(to: string): User {\n    return this;\n  }\n}\nexport const makeItem = (name: string): Item => ({ name, owner: null });\nexport enum Color { Red, Green }\n";
    let other = "export class User { rename() {} }\nexport function makeItem() {}\n";
    let main = "import { Item, User, makeItem } from './lib/model';\nimport * as model from './lib/model';\n\nclass Store {\n  private items: Item[] = [];\n  private user = new User('a', 'b');\n  first() { return this.items[0]; }\n  async go(extra: Item) {\n    const u = await User.load('x');\n    u.rename('y');\n    extra.owner?.rename('z');\n    this.items.forEach((i) => i.owner);\n    this.user.rename('q').id;\n    model.makeItem('m').qty;\n    const made = makeItem('n');\n    made.name;\n    return made;\n  }\n}\nexport const store = new Store();\nstore.go(makeItem('k'));\n";
    let r = R::new(&[("src/lib/model.ts", model), ("src/old/model.ts", other), ("src/main.ts", main)]).await;
    for (at, want) in [
        ("u.§rename('y')", "model.ts: rename(to: string): User {"),
        ("owner?.§rename('z')", "model.ts: rename(to: string): User {"),
        ("i.§owner);", "model.ts: owner: User | null;"),
        ("user.§rename('q')", "model.ts: rename(to: string): User {"),
        ("rename('q').§id", "model.ts: constructor(readonly id: string, private pass: string) {}"),
        ("model.§makeItem", "model.ts: export const makeItem = (name: string): Item => ({ name, owner: null });"),
        ("makeItem('m').§qty", "model.ts: qty?: number;"),
        ("made.§name", "model.ts: name: string;"),
        ("return §made", "main.ts: const made = makeItem('n');"),
        ("store.§go(", "main.ts: async go(extra: Item) {"),
        ("this.§items[0]", "main.ts: private items: Item[] = [];"),
    ] {
        r.check("src/main.ts", at, want).await;
    }
    let typing = |s: &str| main.replacen("    return made;\n", &format!("    {s}\n"), 1);
    assert_eq!(r.names("src/main.ts", &typing("made.§")).await, ["name", "owner", "qty"]);
    assert_eq!(r.names("src/main.ts", &typing("u.§")).await, ["id", "load", "rename"]);
    assert_eq!(r.names("src/main.ts", &typing("this.§")).await, ["first", "go", "items", "user"]);
    assert_eq!(r.names("src/main.ts", &typing("model.§")).await, ["Color", "Item", "User", "makeItem"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn python() {
    let model = "from typing import Optional, List\n\nclass Base:\n    def touch(self) -> None:\n        pass\n\nclass Order(Base):\n    kind: str = 'x'\n    def __init__(self, id: str, lines: List['Line']):\n        self.id = id\n        self.lines = lines\n        self.head: Optional['Line'] = None\n    def total(self, times: int = 1) -> int:\n        return 1\n    def copy(self) -> 'Order':\n        return self\n\nclass Line:\n    def __init__(self):\n        self.qty = 1\n\ndef load(id) -> Order:\n    return Order(id, [])\n";
    let other = "class Order:\n    def total(self):\n        pass\ndef load():\n    pass\n";
    let main = "from shop.model import Order, load\nimport shop.model as m\n\ndef run(given: Order, x):\n    a = load('1')\n    a.total(2)\n    b = Order('2', [])\n    b.copy().touch()\n    given.head.qty\n    for line in given.lines:\n        line.qty += 1\n    m.load('3').id\n    print(a)\n";
    let r = R::new(&[("shop/model.py", model), ("shop/__init__.py", ""), ("old/model.py", other), ("main.py", main)]).await;
    for (at, want) in [
        ("a.§total(2)", "model.py: def total(self, times: int = 1) -> int:"),
        ("copy().§touch()", "model.py: def touch(self) -> None:"),
        ("head.§qty", "model.py: self.qty = 1"),
        ("m.§load('3')", "model.py: def load(id) -> Order:"),
        ("load('3').§id", "model.py: self.id = id"),
        ("print(§a)", "main.py: a = load('1')"),
        ("= §load('1')", "model.py: def load(id) -> Order:"),
    ] {
        r.check("main.py", at, want).await;
    }
    let typing = |s: &str| main.replacen("    print(a)\n", &format!("    {s}\n"), 1);
    assert_eq!(r.names("main.py", &typing("a.§")).await, ["copy", "head", "id", "kind", "lines", "total", "touch"]);
    assert_eq!(r.names("main.py", &typing("m.§")).await, ["Base", "Line", "Order", "load"]);
    assert!(r.names("main.py", &typing("x.§")).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn go_rust_and_kotlin() {
    let store = "package store\n\ntype Base struct {\n\tVersion int\n}\n\ntype Store struct {\n\tBase\n\tName  string\n\titems []*Item\n}\n\ntype Item struct {\n\tQty int\n}\n\nfunc New(name string) (*Store, error) {\n\treturn &Store{Name: name}, nil\n}\n";
    let ops = "package store\n\nfunc (s *Store) First() *Item {\n\treturn s.items[0]\n}\n";
    let main = "package main\n\nimport \"x/store\"\n\nfunc main() {\n\ts, err := store.New(\"a\")\n\ts.First().Qty++\n\tprintln(s.Version, err)\n\tvar t store.Store\n\tt.Name = \"b\"\n}\n";
    let r = R::new(&[("store/store.go", store), ("store/ops.go", ops), ("main.go", main)]).await;
    for (at, want) in [("store.§New(", "store.go: func New(name string) (*Store, error) {"), ("s.§First()", "ops.go: func (s *Store) First() *Item {"), ("First().§Qty", "store.go: Qty int"), ("s.§Version", "store.go: Version int"), ("t.§Name", "store.go: Name  string")] {
        r.check("main.go", at, want).await;
    }
    assert_eq!(r.go("store/ops.go", "s.§items[0]").await, "store.go: items []*Item");
    assert_eq!(r.names("main.go", &main.replace("\tt.Name = \"b\"\n", "\tt.§\n")).await, ["First", "Name", "Version", "items"]);

    let lib = "pub struct Shop {\n    pub name: String,\n    items: Vec<Item>,\n}\npub struct Item {\n    pub qty: u32,\n}\nimpl Shop {\n    pub fn new(name: &str) -> Self {\n        Self { name: name.into(), items: vec![] }\n    }\n    pub fn first(&self) -> Option<&Item> {\n        self.items.first()\n    }\n}\n";
    let main = "use shop::{Item, Shop};\n\nfn show(s: &Shop) {\n    s.first().unwrap().qty;\n    let t = Shop::new(\"a\");\n    t.name.len();\n    let i = Item { qty: 1 };\n    i.qty;\n}\n";
    let r = R::new(&[("src/lib.rs", lib), ("src/main.rs", main)]).await;
    for (at, want) in [("s.§first()", "lib.rs: pub fn first(&self) -> Option<&Item> {"), ("unwrap().§qty", "lib.rs: pub qty: u32,"), ("Shop::§new", "lib.rs: pub fn new(name: &str) -> Self {"), ("t.§name", "lib.rs: pub name: String,"), ("    i.§qty", "lib.rs: pub qty: u32,")] {
        r.check("src/main.rs", at, want).await;
    }
    assert_eq!(r.names("src/main.rs", &main.replace("    i.qty;\n", "    t.§\n")).await, ["first", "items", "name", "new"]);

    let kt = "data class User(val id: Int, private val key: String) {\n    fun rename(to: String): User = this\n}\nobject Db {\n    fun load(id: Int): User {\n        return User(id, \"\")\n    }\n}\n";
    let main = "fun main() {\n    val u = Db.load(1)\n    u.rename(\"a\").id\n    val v = User(2, \"b\")\n    v.id\n}\n";
    let r = R::new(&[("src/User.kt", kt), ("src/Main.kt", main)]).await;
    for (at, want) in [("u.§rename", "User.kt: fun rename(to: String): User = this"), ("rename(\"a\").§id", "User.kt: data class User(val id: Int, private val key: String) {"), ("v.§id", "User.kt: data class User(val id: Int, private val key: String) {"), ("Db.§load", "User.kt: fun load(id: Int): User {")] {
        r.check("src/Main.kt", at, want).await;
    }
}
