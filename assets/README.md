# Rex Silvae assets

Everything the game reads at runtime lives here. Add a folder with a
`config.toml` (and optionally `ilustration.png`) to add content — no code changes.

| Folder | Contents |
|---|---|
| `rules.toml` | global tunables (map, economy, combat, ruins, market, Coalition) |
| `factions/<id>/` | palace AP, start tile, starting deck and materials, hooks |
| `tiles/tiles/<id>/` | tile pools by ring, nodes, optional `[Guards]`, top texture |
| `tiles/nodes/<id>/` | resource nodes (`kind`, `shape`, production, optional `models/*.glb`) |
| `ruins/<id>/` | level, `[Guards]`, `[Loot]`, `[Nodes]` added when explored, `item_tiers` |
| `events/<id>/` | what happens when a ruin is explored, 2+ `[[Option]]`s, by ruin `levels` |
| `hero_cards/cards/<id>/` | hero classes and creatures: stats, modifiers, `[[Action]]`s, price |
| `hero_cards/packs/<id>/` | groups of creatures; `coalition` has `[Scaling]` |
| `item_cards/cards/<id>/` | items: slot, uses, classes, `[Bonus]`, `[[Action]]`s, price, `[Repair]` cost (leave out if it cannot be repaired) |
| `action_cards/cards/<id>/` | action cards: `[Play]` cost, `[Effect]`, `[Buy]` market price |
| `ui/config.toml` | presentation: card/hover sizes per view, camera, animation, notifications |
| `ui/icons`, `ui/fonts` | icons and fonts |

Heroes, items and action cards with `market = true` are shuffled into the one
market deck, `copies` times each.

## Combat actions (`[[Action]]` of heroes and items)

The card text is generated from these values, so it always matches them.

| Key | Meaning |
|---|---|
| `name`, `target` | `"self"`, `"ally"` (another hero), `"friend"` (any of yours), `"team"` (all of yours), `"enemy"` |
| `targets` | up to this many (default 1) |
| `hit = [6, 4]` | 6 hit fields, 4 blank; leave out to always hit |
| `damage`, `fire`, `damage_per = { effect, times }` | damage per point of an effect on the target |
| `detonate = { effect, times }` | remove the effect, dealing `times` damage per point |
| `apply = { bleeding = 2 }`, `apply_self` | effects on the targets / on the user |
| `chance = [{ effect, points, hit }]` | effects with a wheel of their own |
| `heal`, `heal_full`, `heal_self`, `self_damage`, `leech` (percent) | |
| `clear = ["infection"]`, `reduce = { bleeding = 3 }` | remove effects |
| `consume = { effect, times }` | turn your own points into `times` HP each |
| `repair` | uses restored to one chosen item that is not a utility |
| `guard`, `parry`, `parry_damage`, `retaliate`, `retaliate_apply` | reactions |
| `ignore_retaliation`, `ignore_parry`, `ignore_defense` | |
| `second_action` | allows another action in the same round |

Effects: `bleeding infection oily marked strength defense stunned daze curse regeneration`.
Hero `[Modifiers]`: `resist = { effect = extra blank fields }`, `decay = { effect = points per round }`.

## Action card effect keys

`move`, `explore`, `gather`, `add_node`, `gain`, `gain_per_hero`, `convert = {from, to, times}`,
`draw`, `discard`, `boosters = {tier, count}`, `store_card`, `destroy_from_deck`,
`buy_from_market = {kind = "action" | "item" | "hero" | "any", discount = {wood = 2}}`,
`recruit = {hero, count}`, `heal_hero`, `heal_all`, `repair_item = true` or `{discount = {wood = 2}}`, `sell_cards = {to, multiplier}`, `steal`,
`purge_clog`, `destroy_itself`, `unplayable`, `faction_hook`. Unknown keys are refused at startup.

Description text supports `<ap> <food> <wood> <metal> <steel> <salt> <discard> <draw> <move>
<destroyed> <explore> <gather> <repair> <recruit> <build> <store> <heal>` and every effect name.

Paint placeholder pictures for new cards with `python3 tools/generate_assets.py`.
