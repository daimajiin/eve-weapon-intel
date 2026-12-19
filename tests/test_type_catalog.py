"""Regression tests for the offline SDE catalog generator."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "update-type-catalog.py"
SPEC = importlib.util.spec_from_file_location("update_type_catalog", SCRIPT)
CATALOG = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CATALOG)


class TypeCatalogTests(unittest.TestCase):
    def test_localized_npc_names_and_player_ship_collision(self):
        groups = [
            {"_key": 101, "categoryID": 11},
            {"_key": 102, "categoryID": 6},
            {"_key": 53, "categoryID": 7},
            {"_key": 104, "categoryID": 18},
        ]
        types = [
            {"groupID": 101, "name": {"en": "Example NPC", "ru": "Пример НПС", "ja": "テストNPC"}},
            {"groupID": 101, "name": {"en": "Vargur"}},
            {"groupID": 102, "name": {"en": "Vargur"}},
            {"groupID": 53, "name": {"en": "Example Gun", "ru": "Пример орудия"}},
            {"groupID": 104, "name": {"en": "Example Drone"}},
        ]
        with tempfile.TemporaryDirectory() as tmp:
            group_file = Path(tmp) / "groups.jsonl"
            type_file = Path(tmp) / "types.jsonl"
            for path, rows in [(group_file, groups), (type_file, types)]:
                path.write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            catalog = CATALOG.build(type_file, group_file)
        self.assertEqual(
            set(catalog["npc_names"]),
            {"example npc", "пример нпс", "テストnpc"},
        )
        self.assertEqual(catalog["ships"], ["vargur"])
        self.assertEqual(catalog["aliases"]["пример орудия"], "Example Gun")
        self.assertNotIn("example npc", catalog["aliases"])
        self.assertNotIn("example drone", catalog["npc_names"])
        self.assertIn("example gun", catalog["turrets"])


if __name__ == "__main__":
    unittest.main()
