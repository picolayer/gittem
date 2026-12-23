# bookshop.orders

An example [gittem extension](../../../docs/guide/extensions.md): the dashboard and the orders of an invented bookshop, from its REST API, for agents, the command line and gittem's GUI. It is Python with nothing to install, and it comes with a stand-in for the API to try it against.

| Tool | |
|---|---|
| `dashboard` | Open orders, books sold today, titles that run out |
| `stock --title <words>` | Copies in stock, with ISBNs |
| `orders [--status open\|shipped] [--limit <n>]` | The newest orders |
| `reorder --isbn <isbn> --copies <n>` | Buys copies. When an agent calls it, a person approves |

## Try it

1. Copy this folder to `.gittem/extensions/bookshop.orders` in a git repository.
2. Start the stand-in in another terminal: `python3 fake_api.py`.
3. Give it the token. The names an agent may use come from `[secrets]` in `gittem.toml`, which can be this short:

   ```toml
   # gittem.toml
   [secrets]
   stages = ["development"]

   [secrets.agents]
   stages = ["development"]
   ```

   Then `printf demo | gm secrets set BOOKSHOP_TOKEN`, and `gm secrets trust` while the file isn't merged.
4. `gm ext validate bookshop.orders`, then `gm ext trust bookshop.orders`: read what it asks for, and say yes.
5. `gm ext run bookshop.orders stock --title clouds`.

An agent in that repository now has `bookshop.orders.stock` among its tools. When it calls `bookshop.orders.reorder`, gittem's GUI asks you first.

## Make it yours

Change `api` in `config.json` and `network` in the manifest to your API's address, and the tools in `main.py` to your API's calls. `python3 -m unittest` runs the tests, against a stand-in they start themselves.
