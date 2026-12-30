# Rex Silvae assets

Everything the game reads at runtime lives here. Add a folder with a
`config.toml` (and optionally `ilustration.png`) to add content — no code changes.

| Folder | Contents |
|---|---|
| `rules.toml` | global tunables (map radius, win points, market sizes, Coalition) |
| `factions/<id>/` | palace production, start tile, starting deck & army, hooks |
| `tiles/tiles/<id>/` | tile pools by ring, nodes, neutral garrisons, top texture |
| `tiles/nodes/<id>/` | resource nodes (`kind`, `shape`, production, optional `models/*.glb`) |
| `dice/<id>/` | attack wheels: color + 6 fields (0-3 stars) |
| `unit_cards/cards/<id>/` | units: class, HP, supply, dice, recruit cost |
| `unit_cards/neutral_armies/<id>/` | neutral stacks; `coalition` has `[Scaling]` |
| `building_cards/cards/<id>/` | buildings: build cost, production, upkeep, node bonus |
| `action_cards/cards/<id>/` | action cards: `[Play]` cost, `[Effect]`, `[Buy]` market price |
| `events/<id>/` | exploration events with 2+ `[[Option]]`s |
| `ui/config.toml` | presentation: card/hover sizes per view, camera, animation, notifications |
| `ui/icons`, `ui/fonts` | material icons and fonts (DejaVu, Bitstream Vera license) |

## Action card effect keys

`move`, `explore`, `integrate`, `gain`, `gain_per_tile`, `convert = {from, to, times}`,
`draw`, `discard`, `boosters = {tier, count}`, `store_card`, `destroy_from_deck`,
`buy_from_market = {kind, discount = {wood = 2, ...}}`, `recruit = {unit, count}`, `raise_army`, `build`,
`heal_army`, `supply_army`, `sell_cards = {to, multiplier}`, `steal`, `purge_clog`,
`destroy_itself`, `unplayable`, `military`, `faction_hook`.

Description text supports `<ap> <food> <wood> <metal> <steel> <salt> <discard> <draw>
<move> <destroyed> <integrate> <explore> <supply> <recruit> <build> <store> <heal>`.

Regenerate missing placeholder files with `python3 tools/generate_assets.py`
(`--force` overwrites).
