f# Rex Silvae — Detailed Game Design Specification

> **Status:** Authoritative rules specification derived from `ProjectDescription.md` plus the design decisions confirmed with the designer. The original `ProjectDescription.md` remains the source of theme, art direction and intent; wherever the two disagree, **this document wins**.
>
> **Scope of this pass:** exact rules, numbers where given, state machines, data schemas, UI/UX behavior and a small sample content set (rules + schemas + 2–3 examples per type). Values introduced by the designer as tunable defaults are marked **[DEFAULT]** in section 16 so they can be changed in one place.

---

## 1. Confirmed Design Decisions

These supersede ambiguous or contradictory statements in `ProjectDescription.md`.

| Topic | Decision |
|---|---|
| Deliverable | Detailed GDD/spec first (no implementation in this pass) |
| Tech | Bevy native client + authoritative Rust WebSocket server; server also serves a LAN lobby/status website |
| Turn flow | **Simultaneous turns** inside a **board round** |
| Cards per turn | **Exactly 1 card or PASS per turn**, many turns per board round; leftover hand discarded at round end |
| Round end | All players have passed — **no turn cap** |
| Supply model | **Per-army supply stock**, refilled from production of integrated (owned) tiles |
| Map ownership | **Reveal = public info**; **Integrate = ownership** (outline, income, healing) |
| Win condition | **Any surviving friendly army on the center tile** after combat at round end scores 1 of 5 points (not necessarily consecutive) |
| Combat structure | Combat is split into **combat rounds (max 5)**; a new strategy is selected at the beginning of **each combat round** |
| Combat activation | **Tile-entry queue, defenders first** |
| Combat end | Early end on wipe or all-retreat, otherwise 5 combat rounds; survivors hold the tile |
| Combat exchange | **Attacker strikes, defender retaliates**; Ambush suppresses Defense retaliation |
| Income timing | **After combat** (materials income + army supply refill + healing) |
| Dice | Bespoke **named dice assets with distinctive colors** and custom star faces + a **Dice Codex** view; no generic 2d6 pools |
| Map setup | Configurable radius; **each faction has a unique fixed starting tile**, placed symmetrically on the outer ring and revealed at start |
| Multi-side combat | Split into a **reverse-entry gauntlet of 1v1 duels**; original owner fights last; winner carries surviving units & supply |
| Neutrals | All neutral stacks and the Coalition on a tile merge into **one neutral side**, controlled by a **randomly chosen human player** (different each combat, never the opposing player), with full control and secret strategies. **No AI anywhere.** |
| Coalition | Strong neutral army spawns on/contests the **center tile after each board round**, scaling with round number |

---

## 2. Architecture & Authority

### 2.1 Components
- **Server (Rust):** single authoritative process on the LAN host. Owns the complete game state, validates all actions, rolls all random values (map generation, events, dice, market tie-breaks, neutral controller selection), and writes the state file.
- **Client (Bevy, native):** renders 3D board, cards, UI and animations; sends intents (`PlayCard`, `Pass`, `ChooseEventOption`, `ChooseStrategy`, `AssignHits`, `Retreat`, `BuyMarketCard`, `RevealTile`, `IntegrateTile`, …) over WebSocket.
- **LAN website (served by the Rust server):** at the host's LAN IP/port, lets players see open lobbies, create/join a lobby, and get the client connection info. Joining a lobby requires no account — just the LAN address + lobby code.

### 2.2 State authority & save
- The server's **config file is the only source of truth** and is updated atomically after every state transition (write to temp file → rename). Format: TOML for human readability (equivalent JSON snapshot allowed for fast reload).
- The state file includes: lobby/players, map (tile IDs, face-down/revealed/integrated state, node state, armies, unit HP, supply stocks, entry-order counters), each player's hand/deck/discard/reserved cards, market decks and hands, pending simultaneous submissions, pending events, current round/phase, win points, RNG seed/state, and the neutral-controller assignment for active combats.
- **Hidden information filtering:** the server sends each client only its own hand, own/declared strategies, and public state. Secret strategies (own and neutral) are transmitted only after reveal. Reconnecting a player restores their exact view from the state file.
- **No AI:** neutral forces are always driven by a human controller selected by the server. The Coalition is also a neutral side (section 9.4).

### 2.3 Settings (lobby-level, in state file)
| Setting | Default | Notes |
|---|---|---|
| `animation_speed` | `1.0` | Multiplier; `0` = instant |
| `map_radius` | `3` | Configurable; radius 3 = 37 hexes including center |
| `starting_hand_size` | `5` | Per-faction override supported |
| `starting_deck_size` | `12` | **[DEFAULT]** |
| `max_combat_rounds` | `5` | Hard cap |
| `win_points` | `5` | Holding center at round end |

Player count is determined by who joins (no upper hard limit beyond symmetric placement of starter tiles; 2–6 recommended for radius 3).

---

## 3. Resources, Materials & Supply

### 3.1 Materials
Six materials exist, shown in the top info bar as `<Icon><stored>+<income>` (e.g. `🌲25+10`):

| ID | Name | Role |
|---|---|---|
| `ap` | Action Points | Play cards; wasted at end of board round |
| `food` | Food | Recruiting, upkeep, base economy |
| `wood` | Wood | Buildings, mid-tier units |
| `metal` | Metal | Scarce; better units/buildings |
| `steel` | Steel | Very scarce; top-tier cards/units |
| `salt` | Salt | Raccoon currency; from Salt Mines / special cards |

A derived display stat `cards_draw` (cards drawn per board round, default 5) is shown alongside materials. **Steel and metal are intentionally scarce** — no standard map node produces steel; it is created by conversion (Mole Guild, converter cards) or rare events/buildings.

### 3.2 Income & upkeep
At **end of combat** (after all combats of the board round resolve):
1. For each **integrated** tile owned by the player: sum production of all resource nodes on that tile and all active buildings on it, plus building flat production and adjacent-deposit bonuses.
2. Add Palace base production (per faction), plus `cards_draw` and AP income.
3. Sum building upkeep (in materials). If any material's `stored + income` would go negative, **deactivate buildings in order of construction, oldest first** **[DEFAULT]** until all balances are non-negative. Deactivated buildings produce nothing and cost no upkeep; they reactivate automatically when income can sustain them again.
4. Add resulting income to storage. **Unused AP is set to 0** at the end of the board round (wasted).
5. Refill each owned army's supply (section 3.3); heal surviving units (section 5.4).

### 3.3 Supply (per army)
- Every army has its own **supply stock** and a **supply cap = 2 × supply_production**, where `supply_production` is the sum of Supply values of the integrated tiles (and buildings) the army's owner holds **[DEFAULT]**. A minimum of 1 supply_production is granted by the Palace so an army always has some supply.
- After combat at round end, each army on an integrated tile of its owner refills from its owner's supply production up to its cap **[DEFAULT]** (armies on non-owned tiles do not refill; this creates an incentive to integrate territory).
- Strategies spend supply from the army's stock at execution (removed permanently until refill): Defense = 1 × army supply cost, Attack = 1 ×, Ambush = 1.5 ×, Regroup = 0 + replenishment.
- **If an army cannot pay the supply cost of its chosen strategy, it is forced to Regroup** for that combat round.
- `supply_cost` of an army = sum of `supply` values of its living units (negative values increase cost; supply units contribute positive supply that offsets it).

---

## 4. Map

### 4.1 Geometry & generation
- Axial hex coordinates `(q, r)`; radius `R` (configurable, default 3) → all hexes with hex distance ≤ R from `(0,0)` (37 hexes for R=3).
- **Center `(0,0)`:** always revealed at game start, uses a dedicated top texture and a special 3D model, and is the win-condition objective.
- **Starting tiles:** each faction config defines one unique fixed `start_tile`. At setup, N tiles are chosen from the set of faction start tiles and placed on the outer ring (`ring = R`) at even angular spacing (symmetric). They are immediately revealed, with the owning player's Palace/building 3D model, outline color and starting army placed on them. With fewer factions than players, **[DEFAULT]** duplicate faction start tiles are allowed only if more players than factions join, at opposite angles; otherwise players choose distinct factions.
- **Remaining tiles:** drawn from ring-weighted tile pools defined in tile configs (`Ring=[min,max]`). The closer to the center, the richer the node yield and the stronger the neutral armies.
- All non-start, non-center tiles begin **face-down (reverse art)**.

### 4.2 Tile states
| State | Visibility | Gameplay |
|---|---|---|
| `FACE_DOWN` | Reverse art visible to everyone; contents hidden | Cannot move onto or integrate |
| `REVEALED` | Top texture, nodes and neutral armies visible to everyone (map is fully public) | Can move onto; triggers exploration event when revealed |
| `INTEGRATED` | Plus owner-colored hex outline | Owner gains node/building income, supply production, unit healing, and may build on it |

**Reveal** is paid by any player via an Explore/Reveal card (resource + AP cost) and flips the tile **for everyone globally**. The paying player is the "explorer" and receives the exploration event choices.

**Integration** requires a special, expensive (AP + resources) Integrate card, and the tile must be **free of enemy units** (neutral units must also be cleared or absent). Integration grants ownership; an enemy who later clears and integrates the tile takes ownership, capturing any buildings on it **[DEFAULT]**.

### 4.3 Tile 3D presentation & animation
- Hex prism with thickness; assignable 2D texture on top face and bottom (reverse) face.
- Node types (`Wood`, `Metal`, `Food`, extensible: `Salt`, …) are rendered from a per-node-type list of 3D models, placed on the hex. Each node reserves space for a couple of armies.
- Armies on the map render as a **banner in the owner's color with an army index number** (e.g. `P2-3`, `N-1`). Neutral armies use a neutral banner color.
- Tile ownership shown as a colored outline around the hex.
- **Flip animation:** tile lifts upward → rotates 180° → settles back down → resource node models pop in → neutral army banners appear (scaled by `animation_speed`).

### 4.4 Tile config schema
```toml
# assets/tiles/tiles/<tile_id>/config.toml
[Required]
title = "Name"
ring = [2, 1]                     # eligible rings (min..max), inclusive
ilustration = "./ilustration.png" # top-face 2D texture

[Neutrals]                        # neutral army stacks placed on reveal
Small = 5                         # <unit_id> = count
Medium = 1

[Nodes]
big_food = 1                      # <node_id> = count
small_metal = 1
```
```toml
# assets/tiles/nodes/<node_id>/config.toml
[Production]
food = 3
metal = 1
supply = 2                        # [DEFAULT] contributes to army supply_production when integrated
```
Node types are defined by folder (`assets/tiles/nodes/<type>/`), so adding a new node type requires only a new folder with a `config.toml` and 3D model(s).

### 4.5 Exploration events
- Every tile reveal triggers an event chosen from `assets/events/` weighted by ring tier.
- Every event has **two or more options**; each option states its explicit cost and outcome (resources, cards, neutral spawns, damage, integration discount, etc.).
- Better rewards cost more or spawn additional neutral enemies on the revealed tile. Closer-to-center tiles have richer rewards and stronger neutrals.
- Events are resolved synchronously as part of the reveal submission (choosing an option is part of the turn's action confirmation).

---

## 5. Armies & Units

### 5.1 Army model
- Each army belongs to exactly one side: a player or `NEUTRAL`.
- Fields: `owner`, `index` (displayed on banner), `tile`, `units[]` (with current HP), `supply_stock`, `entry_order` (monotonic counter recording when the army entered its current tile), `strategy` (secret during combat round), `has_acted` (per combat round).
- Armies have many unit slots (a "big thing"); a typical combat destroys only part of an enemy army, so the loser normally retreats, ceding the tile while keeping most units to regroup.

### 5.2 Unit types & stats
Two unit classes:
- **Melee:** high health, attacks with melee dice.
- **Ranged:** lower health, attacks with ranged dice; **cannot be hit by enemy melee units while the defending army still has any living melee unit**, except when the defender chose **Regroup** (ranged exposed).
- **Supply units** count as ranged for targeting and provide positive `supply` to offset the army's negative supply.

Unit stats (displayed at the bottom of the unit card so the army plate only needs the card + HP):
`hp`, `supply` (usually negative; positive for supply units), `class` (`melee` | `ranged` | `supply`), `melee_dice`, `ranged_dice`, `recruit_cost`, `tier`.
Higher tiers cost more (food → wood → metal → steel) and consume more supply. The cheapest units (e.g. Rat Militia) cost only Food.

### 5.3 Army plate UI
All armies are public. In Army view, each player has one column of plates; other players and neutrals occupy subsequent rows. In Combat view, the same plates appear in the right-hand queue showing units (and current HP) plus the army's total supply. Within a plate, units are stacked into **two small rows: ranged and melee**.

### 5.4 Healing
At end of round (after combat, during income), a surviving unit regains full HP if its army sits on an **integrated tile owned by its player**. Units on unowned/enemy tiles do not heal.

### 5.5 Retreat
During strategy selection, an army may choose **Retreat**: it moves to an adjacent friendly or neutral (unoccupied-by-enemy) tile, forfeits control of its current tile, and does not fight in that combat. **[DEFAULT]** If no legal destination exists, Retreat is not offered.

### 5.6 Army config schema
```toml
# assets/unit_cards/cards/<unit_id>/config.toml
[Required]
title = "Rat Militia"
description = "<food> 2"
tier = 1
ilustration = "./ilustration.png"
accent = "#8d6e63"
class = "melee"                   # melee | ranged | supply

[Stats]
hp = 3
supply = -1
melee_dice = { rat_bite = 2 }     # <dice_id> = count
ranged_dice = {}

[Recruit]
food = 2
```
```toml
# assets/unit_cards/neutral_armies/<army_id>/config.toml
[Units]
Small = 5
Medium = 1
[banner]
color = "#7f8c8d"
```

---

## 6. Dice & Damage

### 6.1 Named dice assets
Dice are **not** generic polyhedra. Each die is a named asset with its own **distinctive color** and an ordered list of faces bearing `0`, `1` or `2` stars. Units reference die IDs and counts. A `★` (star) is one hit = **1 damage**; a blank face is a miss; `★★` is 2 damage.

```toml
# assets/dice/<dice_id>/config.toml
[Required]
name = "Rat Bite"
color = "#c0392b"                 # unique, distinctive color for this die
faces = [0, 1, 0, 1, 0, 2]        # ordered face values: 0=miss, 1=hit, 2=double hit
category = "melee"                # melee | ranged | special
```
Expected hits per face = `sum(faces) / len(faces)`, shown in the codex.

### 6.2 Dice Codex
A dedicated **Dice Codex** view (accessible from Overview and from the Combat dice area) lists every die in the game: its name, color swatch, 3D/2D die rendering, full face chart, average stars per roll, and which units use it. This lets players know exactly how good a die is before building an army.

### 6.3 Rolling & damage assignment
1. For each attacking army activation: roll **all melee dice first**, sum stars, and the attacker assigns **each point of damage to enemy units of choice** (respecting targeting restrictions and remaining HP; excess damage is discarded, not carried over).
2. Then roll **all ranged dice** and assign ranged damage the same way.
3. Every die of the same type is visually distinct by color; rolled dice stay on the left side of the Combat view for inspection.
4. Damage is applied to the target army's unit HP; a unit at 0 HP is destroyed and removed.

---

## 7. Cards & Decks

### 7.1 Card kinds
| Kind | Asset folder | Purpose |
|---|---|---|
| Action | `assets/action_cards/cards/<id>/` | Played from hand for AP + resources |
| Unit | `assets/unit_cards/cards/<id>/` | Bought from market / recruited into an army |
| Building | `assets/building_cards/cards/<id>/` | Bought from market, placed on owned terrain |

Each asset folder contains `config.toml` and `ilustration.png`; paper art (`obverse_paper_art/art_1.svg`, `art_2.svg`) and `reverse_art.svg` live at the kind's root, so graphics can be swapped without touching rules.

### 7.2 Card attributes
`title`, `description`, `tier` (level; controls outline style — higher tier = fancier outline, stronger effect, higher cost), `ilustration`, `accent` (customizable outline color), `paper`, `[Play]` cost table, `[Buy]` cost table, and effect keys.

- Costs are shown under the illustration window as **icon + number**.
- Description text supports markup tokens replaced at render time by an icon + **colored, bolded** resource name: `<ap>`, `<food>`, `<wood>`, `<metal>`, `<steel>`, `<salt>`, `<discard>`, `<draw>`, `<move>`, `<destroyed>`, `<integrate>`.
- Card effects reference views: selecting a card that needs a view (e.g. Move → Map view) **automatically transitions the camera** to that view (unzoom → smooth pan → zoom in), and flashes only valid targets.

### 7.3 Hand, deck & round flow
- At the start of each board round, draw **5 cards** by default (per-faction setting, plus `cards_draw` bonuses); unused cards are **discarded at the end of the board round**.
- **Reserved / stored cards** ("store one card ready to play off your hand") are kept in a separate row visually separated from the hand and are **not discarded**.
- Hand UI: fan shape at the bottom of the screen, slightly hidden by default; hover or tap raises the card above its neighbors (touch-friendly).
- Round-end animation: camera moves to **Deck view**, hand is placed on the discard pile, new cards are drawn **one by one**.
- Market purchase animation: card flies from market to discard pile / onto the map (building) / into an army (unit).

### 7.4 Card effect catalog (exact keys)
Effect keys are additive; a card may combine any of them in `[Effect]`.

| Effect key | Parameters | Behavior |
|---|---|---|
| `move` | `tiles`, `army_filter` | Select own army, then revealed tile ≤ N hex distance; flashes valid targets |
| `explore` | `tile` | Pay cost, flip a face-down tile globally, open its exploration event |
| `integrate` | `tile` | Integrate a revealed, enemy-free tile into owner's territory |
| `gain` | resource→amount | Add materials/AP immediately |
| `convert` | `from`, `to` | Convert materials at defined ratios |
| `draw` | `count`, `tier?` | Draw cards immediately from deck (reshuffle discard if empty) |
| `discard` | `count` | Discard chosen cards from hand |
| `boosters` | `tier`, `count` | Grant N random cards of a given tier |
| `store_card` | `slots` | Put a card from hand into the reserved off-hand row |
| `destroy_from_deck` | `count` | Permanently remove a chosen card from your deck (rare, expensive) |
| `buy_from_market` | `kind`, `discount` | Buy a Unit/Building/Action card from the shared market |
| `recruit` | `unit_id`, `army` | Add a unit card to an army |
| `self_destruct` | `true` | One-time bonus card removes itself from the deck after play |
| `faction_hook` | `id` | Faction-specific behavior (see section 11) |

### 7.5 Action card config schema
```toml
# assets/action_cards/cards/<card_id>/config.toml
[Required]
title = "Blitz"
description = "<move> by 3 tiles and gain 1 <ap>. gets <destroyed> after use."
tier = 3
ilustration = "./ilustration.png"
accent = "#e74c3c"
view = "map"                      # auto-transition target view after selection

[Play]
ap = 1
move = 3
destroy_itself = true
food = -2

[Effect]
gain = { ap = 1 }
discard = 0

[Buy]
food = -2
```
Upgraded variants live as separate card folders (e.g. `example_card_1_upgraded/`) referencing their own config and illustration; no special upgrade mechanic is required — upgrades are simply distinct cards in the asset pool.

### 7.6 Deck composition
Each faction defines `starting_cards` (list of card IDs, default 12 cards **[DEFAULT]**), plus `draw_per_round` (default 5). Market decks are separate per kind: `action`, `unit`, `building`, each with its own hand size **[DEFAULT]**: action 5, unit 4, building 3. When a deck runs out, its discard pile is reshuffled. Player deck destruction permanently removes a card instance from that player's deck.

---

## 8. Market

- Shared by all players; three separate decks (Action, Unit, Building), each with its own hand size; visible in the Market view.
- Buying a card costs its `[Buy]` resources/AP; the bought card animates into the buyer's discard pile, onto owned terrain (building), or into an army (unit).
- **Simultaneous contention:** if two or more players buy the same market card in the same turn, the server resolves a **dice-off**: each contender rolls, highest wins; ties re-roll until one winner remains. Only the winner pays.
- At the end of each board round, **all remaining market hand cards are discarded**, then the decks are reshuffled from their discard piles for the next round.
- Raccoon-specific cards/buildings/units priced in Salt are included in the same market decks (section 11.1).

---

## 9. Round & Combat State Machines

### 9.1 Board round timeline
```
SETUP → BOARD_ROUND_START → TURN* → BOARD_ROUND_END → COMBAT → INCOME → (win check) → BOARD_ROUND_START
```
1. **BOARD_ROUND_START:** increment `round`; refresh AP from Palace + buildings; draw `draw_per_round` cards (per-faction setting + bonuses); clear passed flags.
2. **TURN (repeat until all players passed):**
   - All active (non-passed) players simultaneously submit **exactly one** card to play (with its targets/options) **or PASS**.
   - Server validates affordability & target legality in submission order-independent fashion; invalid submissions are rejected with an explanation notification and the player may resubmit.
   - Resolve effects; market contentions roll off; tile reveals open their events (the event choice is part of the submission).
   - A player who submits PASS is marked `passed = true` and takes no further turns this round.
   - Card played goes to discard pile (unless `self_destruct`, which removes it).
   - Notification "you are the last player to move" when only one active player remains.
3. **BOARD_ROUND_END:** discard remaining hand (reserved off-hand cards stay); **spawn Coalition army on the center tile** (strength scaling with round number).
4. **COMBAT:** run one combat instance for every tile with ≥ 2 sides (section 9.2–9.4).
5. **WIN CHECK:** every player with **any surviving army on the center tile** after combat gains +1 win point (5 total to win, need not be consecutive).
6. **INCOME:** materials income, building upkeep/deactivation, army supply refill, unit healing, AP waste; then next board round.

### 9.2 Building combat instances & the 1v1 gauntlet
- A tile has one side per distinct player with an army there, **plus at most one merged neutral side** (all tile neutral stacks + Coalition on that tile merge into one side).
- **2 sides:** one 1v1 duel.
- **>2 sides:** split into several 1v1 duels in a **reverse-entry gauntlet**:
  - Order all sides by `entry_order` of their armies on the tile (the original owner / earliest entrant fights **last**).
  - The two most recent entrants duel first. The survivor keeps its **remaining units, HP and supply stock** and immediately faces the next earlier entrant, and so on until the original owner is faced.
  - The final survivor holds the tile.
- **Neutral human controller:** for every 1v1 involving the neutral side, the server randomly selects one connected human player **other than the opposing player**, choosing a **different player for each combat** (avoiding immediate repeats when >2 eligible). That player has **full control** of the neutral army (strategy choice, dice, hit assignment), with strategies kept secret until reveal. **No AI.**

### 9.3 Combat round (max 5)
At the beginning of **each combat round**, both sides of the 1v1 secretly select a strategy for each of their armies on the tile (and may choose Retreat).

**Strategies:**
| Strategy | Supply cost | Effect |
|---|---|---|
| **Defense** | 1 × army supply cost | Takes no offensive action; **retaliates once** when attacked this combat round. |
| **Attack** | 1 × army supply cost | Strikes the enemy (melee dice then ranged dice); defender retaliates if it chose Defense/Attack and Ambush did not cancel it. |
| **Ambush** | 1.5 × army supply cost | Strikes **before Attack damage** in the combat round; if the defender chose Defense, its retaliation is cancelled. |
| **Regroup** | 0 | Adds supply equal to the owner's supply production, up to cap `2 × production`; **cannot attack or retaliate**; enemy melee may hit your ranged units this combat round. |
| **Retreat** | 0 | Declared during strategy selection; army leaves to an adjacent friendly/neutral tile before strikes, forfeiting control. |

**Insufficient supply:** if an army cannot pay its chosen strategy's cost, it is **forced to Regroup** for that combat round (telegraphed to the opponent because no supplies were spent).

**Activation order:** armies act in **tile-entry order, with armies that were already on the tile before the combat began acting first**. Each army executes its revealed strategy **once per combat round**:
1. Retreats execute first (they are declared during strategy selection).
2. Ambush strikes resolve before Attack strikes, pre-empting the queue for **damage ordering only** (activation still happens in queue order).
3. On an Attack/Ambush activation: spend supply → roll melee dice, assign melee damage → roll ranged dice, assign ranged damage (targeting rules apply unless defender chose Regroup). If the defender's strategy is Defense, it **retaliates immediately** (melee then ranged) as its action for this round — unless the attacker chose Ambush, which cancels that retaliation. If the defender chose Attack/Ambush, it resolves on its own activation instead.
4. On a Defense activation: pay its 1 × supply cost **once** (if it has not already paid it by retaliating earlier in this combat round), take no offensive action. Its action is consumed when it retaliates.
5. On a Regroup activation: replenish supply, no attack, no retaliation, ranged exposed.

The combat round ends when **every army in the fight has acted**. If both sides chose the same strategy, the tile-entry queue breaks the tie. Repeat up to **5 combat rounds**; end early when one side has no armies left on the tile or all its armies have retreated. **Survivors hold the tile**; a defeated side retreats with its surviving units so it can regroup.

### 9.4 Coalition
After each board round, the server spawns a **strong Coalition neutral army** on the center tile (or adds it to the existing merged neutral side there). Its unit composition scales with `round` **[DEFAULT]**: base stack + 1 Medium unit per round, +1 Heavy unit every 2 rounds. Because all neutral armies on a tile are one neutral side, any fight on the center against the Coalition is a 1v1 between the player(s) on the center (via the gauntlet) and the Coalition, whose controller is a randomly chosen human other than the opposing player.

---

## 10. Factions

Every faction has a **unique fixed starting tile** (section 4.1), a Palace building with faction-specific base production, and a unique starting card set that shapes its playstyle.

### 10.1 Greedy Raccoons
- **Currency:** Salt. Palace gives **fewer AP** **[DEFAULT]: 2 AP, 3 Food, 0 Wood/Metal/Steel, 0 Salt**.
- `faction_hook:salt_to_ap` card: **8 Salt → 2 AP + 1 card draw**.
- `faction_hook:sell_hand_for_salt` card: sell **any number of cards from hand** for **2 × each card's `[Buy]` cost converted into Salt** **[DEFAULT conversion: 1 material = 1 Salt]**.
- Special card `faction_hook:build_salt_mine`: build a **Salt Mine** building for Food + Wood.
- Additional Salt-priced cards/buildings/units appear in the market, allowing materials or units to be bought with Salt.

### 10.2 Zombie Fungus
- Combat- and horde-focused. Palace **[DEFAULT]: 3 AP, 4 Food**.
- `faction_hook:summon_dead`: summon a **Dead Militia** unit for a small amount of Food (weak dice, low HP, very cheap).
- `faction_hook:combat_food`: gain a standard amount of Food after each combat **[DEFAULT]: +3 Food per combat participated in**.

### 10.3 Cat Republic
- Palace generates **only 1 AP** **[DEFAULT]**, plus 4 Food.
- Strong action cards: **"Message to the Nation"**, **"Hold a Nationalist Rally"** (AP boosts), **"Nationalize Industry"** (draw cards for AP).
- **Pacifist penalty:** every military-related card — buying new units, integrating new terrain, or moving an army — forces the player to draw **2 [DEFAULT]** useless **"Propaganda Pamphlet"** cards (0 AP, no effect, cannot be played) into their hand/discard, clogging the deck.

### 10.4 Mole Guild
- Palace **[DEFAULT]: 3 AP, 3 Food, 2 Metal**.
- Cards to gain Metal and to convert Wood + Metal → **Steel** (`faction_hook:forge_steel`), enabling expensive Steel cards much earlier than other factions.
- Mediocre in other fields (fewer combat/AP cards).

---

## 11. UI & UX Specification

### 11.1 Views
All views except Combat are reachable from **Overview**, the central hub:
- **Overview:** hub showing clickable representations of Map, Deck, Army view and Market; back button at top of screen; unzooming the current view enough also returns to Overview.
- **Deck:** shows all used cards (discard/destroyed log) and all cards currently in your deck; includes off-hand reserved cards.
- **Map:** full hex board; select tiles to reveal/integrate/build, select own armies and movement targets.
- **Army view:** plates with armies and their unit cards; one column per player, other players and neutrals on subsequent rows; all armies public.
- **Market:** three sections (Action, Unit, Building) with their current hands and costs.
- **Combat (automatic only):** never reachable from Overview; entered automatically when combat starts. Cards and Materials UI are **hidden**. On the **right**, a queue of army plates (same plates as Army view) displaying units, current HP and the army's total supply; next to each army in the queue, its **strategy card** with written strategy and queue index. On the **left**, the dice-throwing area with rolled dice and hit assignment; includes a shortcut to the **Dice Codex**.
- **Dice Codex:** full catalog of dice with colors, faces, average hits and units using them.
- **Event modal:** 2+ clearly labeled options with costs and rewards.

**View transition:** camera only moves — unzoom, pan smoothly to the target view, zoom in. Overview → Map happens by clicking the map; Overview → Deck by clicking the deck of cards, etc.

### 11.2 Camera & input
- Zoom with scroll / pinch; **hold left-click + drag** to pan (touch: one-finger drag on non-interactive area).
- Touchscreen-friendly large hit areas everywhere.

### 11.3 Highlighting & feedback
- **All clickable elements are highlighted.**
- When only certain targets are valid, they **flash with a subtle animated border**: e.g. after selecting a movement card, only your own armies flash; after selecting an army, only revealed tiles within N hex distance flash.
- Invalid click → small round notification from the top: `This action is invalid — <Explanation>`.

### 11.4 Info bar & notifications
- Persistent bar: `<MaterialIcon>25+10` for **AP, Food, Wood, Metal, Steel, Salt** and **Cards Draw per turn** (stored + income).
- **Quick notification system:** small round window sliding from the top of the screen, used for: "you are the last player to move", "enemy units on your territory", "this action is invalid — <explanation>", "error — <reason>".

### 11.5 Animations
- Scale all animation timings by `animation_speed`.
- Tile flip: lift → rotate → drop → nodes & units appear.
- Round end: camera → Deck view → hand onto discard pile → draw cards one by one.
- Market purchase: card flies from market to discard pile / terrain / army.
- View switching: smooth camera unzoom/pan/zoom.

---

## 12. Asset Folder Structure (`/assets`)

Everything is loaded at runtime so new content requires no code changes:

```
assets/
├── factions/<faction_id>/config.toml          # Palace, start_tile, starting_cards, draw_per_round, hooks
├── tiles/
│   ├── reverse_art.svg
│   ├── tiles/<tile_id>/{config.toml, ilustration.png}
│   └── nodes/<type>/{config.toml, models/*.glb}
├── dice/<dice_id>/config.toml                # name, color, faces, category
├── units/
│   ├── obverse_paper_art/art_1.svg, art_2.svg
│   ├── reverse_art.svg
│   ├── cards/<unit_id>/{config.toml, ilustration.png}
│   └── neutral_armies/<army_id>/config.toml
├── action_cards/
│   ├── obverse_paper_art/art_1.svg, art_2.svg
│   ├── reverse_art.svg
│   └── cards/<card_id>/{config.toml, ilustration.png}
├── building_cards/
│   ├── obverse_paper_art/art_1.svg, art_2.svg
│   ├── reverse_art.svg
│   └── cards/<card_id>/{config.toml, ilustration.png}
├── events/<event_id>/config.toml             # ring weights, 2+ options
├── models/                                   # 3D low-poly models for nodes, armies, Palace, center
└── ui/                                       # icons, papers, outlines by tier
```

Base structure mirrors `ProjectDescription/example_assets_structure/`; node types, dice, factions, events and buildings extend it in the same pattern.

---

## 13. Small Sample Content (all numbers **[DEFAULT]**)

### Dice
| ID | Name | Color | Faces | Avg stars |
|---|---|---|---|---|
| `rat_bite` | Rat Bite | `#c0392b` | `[0,1,0,1,0,2]` | 0.67 |
| `militia_club` | Militia Club | `#d35400` | `[0,0,1,1,2,0]` | 0.67 |
| `longbow` | Longbow Volley | `#2980b9` | `[0,1,1,2,0,1]` | 0.83 |
| `steel_axe` | Steel Axe | `#8e44ad` | `[1,0,2,1,2,0]` | 1.00 |

### Units
| Unit | Class | HP | Supply | Dice | Recruit |
|---|---|---|---|---|---|
| Rat Militia | melee | 3 | -1 | 2× `rat_bite` | 2 Food |
| Dead Militia (Zombie Fungus) | melee | 2 | -1 | 1× `militia_club` | 1 Food |
| Supply Badger | supply (ranged) | 3 | +3 | 1× `longbow` | 2 Food, 1 Wood |
| Iron Guard | melee | 8 | -4 | 2× `steel_axe` | 2 Food, 2 Metal, 1 Steel |

### Buildings
| Building | Cost | Production / Effect | Upkeep |
|---|---|---|---|
| Palace (per faction) | starting | faction base AP/Food/Metal | — |
| Salt Mine (Raccoons) | 3 Food, 3 Wood | +2 Salt, +1 Supply | 1 Food |
| Granary | 4 Wood, 2 Metal | +3 Food, +1 Supply, +1 card draw / 2 rounds | 1 Food |
| Foundry | 5 Wood, 4 Metal | +1 Metal, adjacent Metal nodes +1; enables Steel conversion | 1 Wood, 1 Metal |

### Action cards
| Card | Tier | `[Play]` | Effect |
|---|---|---|---|
| Scout the Woods | 1 | 1 AP, 1 Food | Reveal 1 adjacent face-down tile and resolve its event; `view = "map"` |
| March | 2 | 1 AP, 2 Food | Move 1 army up to 2 revealed tiles; `view = "map"` |
| Blitz | 3 | 1 AP, 2 Food | Move 1 army up to 3 tiles, gain 1 AP, `destroy_itself = true` |
| Forge Steel | 2 | 1 AP, 2 Wood, 2 Metal | Convert into 1 Steel; `view = "market"` |
| Store Order | 2 | 1 AP | Move 1 card from hand to the reserved off-hand row; `view = "deck"` |

### Exploration event (sample)
```toml
# assets/events/rich_glade/config.toml
[Required]
title = "Rich Glade"
ring = [2, 3]
weight = 3

[[Option]]
label = "Harvest carefully"
cost = { ap = 1, food = 2 }
reward = { wood = 4, food = 2 }

[[Option]]
label = "Press deeper"
cost = { ap = 1, food = 2 }
reward = { metal = 3, cards = 1 }
spawn_neutrals = { Small = 4 }
```

---

## 14. Open / Proposed Defaults to Review

These values were not in the description and are proposed defaults; all are runtime-configurable:

1. Starting deck size = 12 cards; draw per round = 5 (faction override).
2. Market hand sizes: Action 5, Unit 4, Building 3.
3. Building deactivation order = **oldest built first**.
4. Building capture when an enemy integrates a tile with your building on it = **captured by new owner**.
5. Cat Republic military penalty = **2 Propaganda Pamphlet cards** per military action.
6. Zombie Fungus combat Food bonus = **+3 Food per combat participated in**.
7. Coalition scaling = base stack + 1 Medium per round + 1 Heavy every 2 rounds.
8. Army supply refill = only armies standing on integrated tiles owned by their player; cap = `2 × owner supply production`; minimum Palace production = 1.
9. Supply cost of Defense is paid once (on activation or on retaliation, whichever comes first); retaliation is triggered at most once per combat round.
10. Exact faction starting deck lists and the full card/units/buildings asset set are still to be authored when implementation begins.
