import unittest

from main import answer


def call(tool, **args):
    params = {"name": tool, "arguments": args}
    return answer({"id": 1, "method": "tools/call", "params": params})["result"]


class Tools(unittest.TestCase):
    def test_greet(self):
        self.assertEqual(call("greet", name="Ada")["content"][0]["text"], "Hello, Ada")

    def test_an_error_is_an_answer(self):
        self.assertTrue(call("greet")["isError"])

    def test_every_tool_is_described(self):
        for tool in answer({"id": 1, "method": "tools/list"})["result"]["tools"]:
            self.assertTrue(tool["description"] and tool["inputSchema"], tool["name"])


if __name__ == "__main__":
    unittest.main()
