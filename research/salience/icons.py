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
CRICKET = named("CRICKET")
NAMES = {
    "[Tt]hunder": under("a low rumble"), "[Ww]ind": under("wind"),
    # Only in the Garden, as (line, fill).
    "[Ww]ater|[Ss]tream": ("M2 7c2.5 0 2.5 2 5 2s2.5-2 5-2 2.5 2 5 2 2.5-2 5-2M2 13c2.5 0 2.5 2 5 2s2.5-2 5-2 2.5 2 5 2 2.5-2 5-2M2 19c2.5 0 2.5 2 5 2s2.5-2 5-2 2.5 2 5 2 2.5-2 5-2", ""),
    "[Ff]ire": ("M12 2.5c.5 4 5.5 6 5.5 11.5a5.5 5.5 0 0 1-11 0c0-2.500 1.200-4 2.500-5.500.3 1.500 1 2.300 2 2.500C10.500 8 10.500 5 12 2.500zM12 21.500", ""),
    "[Aa]ircraft": ("", "M11 3.200a1 1 0 0 1 2 0V9l8 5v2l-8-2.500v5l2.500 2V22L12 21l-3.500 1v-1.500l2.500-2v-5L3 16v-2l8-5z"),
    "[Tt]rain": ("M7 3h10a2 2 0 0 1 2 2v10a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3V5a2 2 0 0 1 2-2zM5 11h14M8 18l-2.500 3.500M16 18l2.500 3.500", "M7.500 14.500a1.200 1.200 0 1 0 2.400 0a1.200 1.200 0 1 0-2.400 0zM14.100 14.500a1.200 1.200 0 1 0 2.400 0a1.200 1.200 0 1 0-2.400 0z"),
    "[Tt]ools|[Hh]ammer|[Pp]ower tool|[Cc]hainsaw|[Ss]awing": ("M13 9.500L4 18.500a1.800 1.800 0 0 0 2.500 2.500l9-9M10.500 7L14 3.500c2-1 4.500-.5 6 1l-2 2 2.500 2.500-3 3z", ""),
    "[Cc]licks": ("M12 2.500v4M12 17.500v4M2.500 12h4M17.500 12h4M5.300 5.300l2.800 2.800M15.900 15.900l2.800 2.800M18.700 5.300l-2.800 2.800M8.100 15.900l-2.800 2.800", ""),
    "[Aa]larm|[Ss]iren|[Hh]orn": ("M7 18v-6a5 5 0 0 1 10 0v6M4 21.500v-3.500h16v3.500zM12 2v2.500M3.500 5.500l2 1.800M20.500 5.500l-2 1.800M12 11v3", ""),
    "[Ll]aughter": ("M2.500 12a9.500 9.500 0 1 0 19 0a9.500 9.500 0 1 0-19 0M7 9.500l2-1.500 2 1.500M13 9.500l2-1.500 2 1.500", "M6.500 13h11c0 3.500-2.500 5.500-5.500 5.500S6.500 16.500 6.500 13z"),
    "[Cc]rying": ("M2.500 12a9.500 9.500 0 1 0 19 0a9.500 9.500 0 1 0-19 0M8 17.500c2-2.500 6-2.500 8 0M7 9h3M14 9h3M8.500 11.500v3M15.500 11.500v3", ""),
    "[Aa]pplause|[Cc]lapping": ("M8 21c-3-1-4.500-3.500-4.500-6.500V9.500a1.500 1.500 0 0 1 3 0V6a1.500 1.500 0 0 1 3 0v-.500a1.500 1.500 0 0 1 3 0V14M14 21c4 0 6.500-3 6.500-7V9a1.500 1.500 0 0 0-3 0v2.500M12.500 11l-2 3M17 2l-1 3M21 4l-2 2", ""),
    "[Cc]rowd": ("M2 20c0-3.500 2-5.500 4.500-5.500S11 16.500 11 20M13 20c0-3.500 2-5.500 4.500-5.500S22 16.500 22 20M8.500 12c.7-1.500 2-2.300 3.500-2.300s2.800.8 3.500 2.300", "M4.300 10.500a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0-4.400 0zM15.300 10.500a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0-4.400 0zM9.800 5.500a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0-4.400 0z"),
    "[Ff]ootsteps": ("", "M7.500 2C10 2 11 4.500 11 7c0 2-.8 3.500-1 5H5.500C5.200 10 4 9 4 6.500 4 4 5.200 2 7.500 2zM5.700 13.500H10c0 2-.700 3.500-2.200 3.500s-2.100-1.500-2.100-3.500zM16.500 7C19 7 20 9 20 11.500c0 2.500-1.200 3.500-1.500 5.500H14c-.2-1.500-1-3-1-5C13 9.500 14 7 16.500 7zM14 18.500h4.300c0 2-.6 3.500-2.100 3.500S14 20.500 14 18.500z"),
}
# The instruments, as (line, fill). They are only in the Garden.
PLAYERS = {
    "Drums": ("M3 10.5v6c0 2 4 3.5 9 3.5s9-1.5 9-3.5v-6M3 10.5a9 3.5 0 1 0 18 0a9 3.5 0 1 0-18 0M6 2.5l4.5 6.5M18 2.5l-4.5 6.5", ""),
    "Voice": ("M5 11a7 7 0 0 0 14 0M12 18v3.5M8.5 21.5h7", "M12 2a3.5 3.5 0 0 0-3.5 3.5V11a3.5 3.5 0 0 0 7 0V5.5A3.5 3.5 0 0 0 12 2z"),
    "Strings": ("M13 11L20 4M18.5 2.5l3 3M2.5 7.5L16.5 21.5", "M9.5 8.5c1.6-1.6 3.3-.7 4.2.3s2 2.7.4 4.3c-.9.9-1.9.7-2.2 2-.4 1.7.2 2.7-1.2 4.1-1.9 1.9-5 1.4-6.5-.2S2 14.3 3.9 12.4c1.4-1.4 2.4-.8 4-1.2 1.2-.3.7-1.8 1.6-2.7z"),
    "Guitar": ("M12.5 11.5L20 4M18 2.5l3.5 3.5", "M9.5 8.5c1.6-1.6 3.3-.7 4.2.3s2 2.7.4 4.3c-.9.9-1.9.7-2.2 2-.4 1.7.2 2.7-1.2 4.1-1.9 1.9-5 1.4-6.5-.2S2 14.3 3.9 12.4c1.4-1.4 2.4-.8 4-1.2 1.2-.3.7-1.8 1.6-2.7z"),
    "Keys": ("M3 5h18v14H3zM9 13v6M15 13v6", "M7.2 5h3.6v8H7.2zM13.2 5h3.6v8h-3.6z"),
    "Wind": ("M2.5 9.5v5M2.5 12H14M14 12c3.5 0 5.5-2 7.5-5v10c-2-3-4-5-7.5-5M6.5 12v3a2.5 2.5 0 0 0 2.5 2.5h2a2.5 2.5 0 0 0 2.5-2.5v-3M7.5 9V6.5M10 9V6.5M12.5 9V6.5", ""),
    "Bass": ("M12 12V3M10 3h4M10 5.500h4M12 21.500V23", "M12 8.500c1.500 0 2.800 1 2.800 2.500 0 1.200-.8 1.500-.8 2.500s2.500 1.800 2.500 4.500-2 4-4.500 4-4.500-1.300-4.500-4S10 14.500 10 13.500s-.800-1.300-.800-2.500c0-1.500 1.300-2.500 2.800-2.500z"),
    "Piano": ("M3 5h18v14H3zM9 13v6M15 13v6", "M7.2 5h3.6v8H7.2zM13.2 5h3.6v8h-3.6z"),
    "Organ": ("M4 21V8l1.500-2L7 8v13M8.500 21V5L10 3l1.500 2v16M13 21V5l1.500-2L16 5v16M17.500 21V8L19 6l1.500 2v13M3 21h18.500", ""),
    "Bells": ("M12 2.500V5M5 17c1.500-1.500 2-3.500 2-6.500a5 5 0 0 1 10 0c0 3 .5 5 2 6.500z", "M9.800 18.500h4.400a2.200 2.200 0 0 1-4.400 0z"),
    "Brass": ("M2.5 9.5v5M2.5 12H14M14 12c3.5 0 5.5-2 7.5-5v10c-2-3-4-5-7.5-5M6.5 12v3a2.5 2.5 0 0 0 2.5 2.5h2a2.5 2.5 0 0 0 2.5-2.5v-3M7.5 9V6.5M10 9V6.5M12.500 9V6.5", ""),
    "Woodwind": ("M3 18.500L18.500 3l2.500 2.500L5.500 21zM15 6.500l2.500 2.500", "M7.200 15.800a.9.9 0 1 0 1.800 0a.9.9 0 1 0-1.800 0zM9.700 13.300a.9.9 0 1 0 1.800 0a.9.9 0 1 0-1.800 0zM12.200 10.800a.9.9 0 1 0 1.800 0a.9.9 0 1 0-1.800 0z"),
    "Synth": ("M2 17l6.5-10v10l6.5-10v10l6.5-10v10", ""),
}

if __name__ == "__main__":
    (HERE / "viewer/icons.js").write_text(f"""// Written by ../icons.py from the app's own icons. Change them there.
const GROUPS = {json.dumps(GROUPS, indent=2)}
// A source whose name says more than its group.
const NAMES = {json.dumps(NAMES, indent=2)}
const CRICKET = {json.dumps(CRICKET)}
const PLAYERS = {json.dumps(PLAYERS, indent=2)}

// The icon of a source, as text for a page. Empty for a group without one.
export function icon({{name = '', group = '', player = ''}}) {{
  // A Water Rail is a bird, not water.
  const own = ['People', 'Weather and water', 'Machines'].includes(group) ? NAMES : group === 'Insects' ? {{'[Cc]ricket': CRICKET}} : {{}}
  const q = PLAYERS[player] || Object.entries(own).find(([k]) => new RegExp('\\\\b(' + k + ')(s|storm)?\\\\b').test(name))?.[1] || GROUPS[group]
  return q ? `<svg class="kind" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${{q[0]}}"/><path d="${{q[1]}}" fill="currentColor" fill-rule="evenodd" stroke="none"/></svg>` : ''
}}
""")
    print(len(GROUPS), "groups,", len(NAMES), "names")
