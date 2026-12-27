"""Writes viewer/icons.js: the app's icons for kinds of sound, from
src/components/pip/sound_icons.rs, for the groups of sources here.

  python3 icons.py
"""

import json
import re
from pathlib import Path

HERE = Path(__file__).parent
RUST = (HERE / "../../src/components/pip/sound_icons.rs").read_text()
ICON = re.compile(r'line:\s*"([^"]*)",\s*fill:\s*"([^"]*)"')


def named(name):
    """The icon of a constant."""
    return ICON.search(RUST, RUST.index(f"const {name}: SoundIcon")).groups()


def under(comment):
    """The first icon after a comment."""
    return ICON.search(RUST, RUST.index(f"    // {comment}\n")).groups()


GROUPS = {
    "Birds": named("BIRD"), "Insects": under("insects"), "Frogs": under("trilling frogs"), "Mammals": under("animal calls"),
    "People": under("people talking"), "Music": named("MUSIC"), "Weather and water": under("rain"), "Machines": under("a motor"),
}
NAMES = {"[Tt]hunder": under("a low rumble"), "[Ww]ind": under("wind"), "[Cc]ricket": named("CRICKET")}

if __name__ == "__main__":
    (HERE / "viewer/icons.js").write_text(f"""// Written by ../icons.py from the app's own icons. Change them there.
const GROUPS = {json.dumps(GROUPS, indent=2)}
// A source whose name says more than its group.
const NAMES = {json.dumps(NAMES, indent=2)}

// The icon of a source, as text for a page. Empty for a group without one.
export function icon({{name = '', group = ''}}) {{
  const q = Object.entries(NAMES).find(([k]) => new RegExp('\\\\b' + k + '(s|storm)?\\\\b').test(name))?.[1] || GROUPS[group]
  return q ? `<svg class="kind" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${{q[0]}}"/><path d="${{q[1]}}" fill="currentColor" fill-rule="evenodd" stroke="none"/></svg>` : ''
}}
""")
    print(len(GROUPS), "groups,", len(NAMES), "names")
