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
# The instruments, as (line, fill). They are only in the Garden.
PLAYERS = {
    "Drums": ("M3 10.5v6c0 2 4 3.5 9 3.5s9-1.5 9-3.5v-6M3 10.5a9 3.5 0 1 0 18 0a9 3.5 0 1 0-18 0M6 2.5l4.5 6.5M18 2.5l-4.5 6.5", ""),
    "Voice": ("M5 11a7 7 0 0 0 14 0M12 18v3.5M8.5 21.5h7", "M12 2a3.5 3.5 0 0 0-3.5 3.5V11a3.5 3.5 0 0 0 7 0V5.5A3.5 3.5 0 0 0 12 2z"),
    "Strings": ("M13 11L20 4M18.5 2.5l3 3M2.5 7.5L16.5 21.5", "M9.5 8.5c1.6-1.6 3.3-.7 4.2.3s2 2.7.4 4.3c-.9.9-1.9.7-2.2 2-.4 1.7.2 2.7-1.2 4.1-1.9 1.9-5 1.4-6.5-.2S2 14.3 3.9 12.4c1.4-1.4 2.4-.8 4-1.2 1.2-.3.7-1.8 1.6-2.7z"),
    "Guitar": ("M12.5 11.5L20 4M18 2.5l3.5 3.5", "M9.5 8.5c1.6-1.6 3.3-.7 4.2.3s2 2.7.4 4.3c-.9.9-1.9.7-2.2 2-.4 1.7.2 2.7-1.2 4.1-1.9 1.9-5 1.4-6.5-.2S2 14.3 3.9 12.4c1.4-1.4 2.4-.8 4-1.2 1.2-.3.7-1.8 1.6-2.7z"),
    "Keys": ("M3 5h18v14H3zM9 13v6M15 13v6", "M7.2 5h3.6v8H7.2zM13.2 5h3.6v8h-3.6z"),
    "Wind": ("M2.5 9.5v5M2.5 12H14M14 12c3.5 0 5.5-2 7.5-5v10c-2-3-4-5-7.5-5M6.5 12v3a2.5 2.5 0 0 0 2.5 2.5h2a2.5 2.5 0 0 0 2.5-2.5v-3M7.5 9V6.5M10 9V6.5M12.5 9V6.5", ""),
    "Synth": ("M2 17l6.5-10v10l6.5-10v10l6.5-10v10", ""),
}

if __name__ == "__main__":
    (HERE / "viewer/icons.js").write_text(f"""// Written by ../icons.py from the app's own icons. Change them there.
const GROUPS = {json.dumps(GROUPS, indent=2)}
// A source whose name says more than its group.
const NAMES = {json.dumps(NAMES, indent=2)}
const PLAYERS = {json.dumps(PLAYERS, indent=2)}

// The icon of a source, as text for a page. Empty for a group without one.
export function icon({{name = '', group = '', player = ''}}) {{
  const q = PLAYERS[player] || Object.entries(NAMES).find(([k]) => new RegExp('\\\\b' + k + '(s|storm)?\\\\b').test(name))?.[1] || GROUPS[group]
  return q ? `<svg class="kind" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${{q[0]}}"/><path d="${{q[1]}}" fill="currentColor" fill-rule="evenodd" stroke="none"/></svg>` : ''
}}
""")
    print(len(GROUPS), "groups,", len(NAMES), "names")
