# Rex Silvae — Detailed Game Design Specification

> **Status:** Authoritative rules specification. It follows `ProjectDescription.md` for theme and art direction and `rework.md` for the hero rework; wherever they disagree, **this document wins**. Numbers live in `assets/` and can be changed there without touching code.
>
> Points marked **[DEFAULT]** were not specified by the designer and are open to change.

---

## 1. The game in short

Players lead a faction and a handful of heroes through a forest that is visible from the start. Tiles cannot be owned: materials pile up on them until a hero ends the round there and takes everything. Heroes buy items, explore guarded ruins and fight each other. Whoever holds the **Heartwood** (center tile) at the end of five rounds (not necessarily in a row) is crowned.

| Topic | Decision |
|---|---|
| Turn flow | Simultaneous turns inside a board round: one card or PASS per turn, until everyone has passed |
| Ownership | None. The home tile only marks where new heroes arrive |
| Income | Gathered by heroes at the end of a round, after the battles. Palaces only give AP and 1 food |
| Movement | Only with cards; any tile can be entered |
| Armies | Every hero is its own token. Heroes of one player on the same tile fight as a team |
| Combat | Secret orders every combat round, carried out by initiative. No round cap |
| Hero death | Permanent. Items stay on the tile for whoever gathers it |
| Neutrals | Only in ruins and on the Heartwood, always commanded by a human player. **No AI anywhere** |

## 2. Architecture

- **Server (Rust):** authoritative; owns the state, validates every action, rolls every random value, saves each lobby atomically to one TOML file after every change.
- **Client (Bevy, native and browser):** renders and sends intents only.
- **Hidden information:** hands, deck order and unrevealed combat orders are never sent to other players.

### 2.3 Settings (`assets/rules.toml`)
| Setting | Default | Notes |
|---|---|---|
| `map_radius` | 3 | 37 tiles; adjustable in the lobby |
| `win_points` | 5 | adjustable in the lobby |
| `max_heroes` | 6 | heroes one player can lead **[DEFAULT]** |
| `starting_rounds` | 1 | rounds of production lying on every tile at the start **[DEFAULT]** |
| `retreat_after` | 3 | combat rounds before a hero may retreat |
| `level_1`, `level_2` | 5, 3 | ruins on a radius-3 map **[DEFAULT]** |
| Market `hand` | 10 | cards on offer each round **[DEFAULT]** |

---

## 3. Economy

### 3.1 Materials
AP, Food, Wood, Metal, Steel, Salt. AP is refreshed every round and lost if unused; everything else is stored. **Food** feeds almost every action (marching, exploring, trading, healing, hiring), **wood** and **metal** make and mend equipment, **salt** buys favours, **steel** the best armor. Every action card costs some material besides AP; the exceptions are Forage, so that food can always be found, and cards whose effect names its own price (repairs, Salt for Time).

### 3.2 Production and gathering
At the end of every board round, after all battles:
1. Every tile produces: the sum of its nodes is added to what already lies there. Nothing is lost if nobody comes, so a weak tile left alone for many rounds is worth a trip.
2. Every tile held by heroes of a single player is gathered: that player takes **all** the materials and items lying on it, plus the faction's gathering bonus.
3. Palaces give their AP and 1 food, so that nobody is ever stranded without food to march.

If several sides stand on a tile they fight first (section 6). A hero that retreated this round gathers nothing **[DEFAULT]**.

### 3.3 Tiles
Most tiles give 1-2 food or wood. Salt, metal and richer tiles are rare and lie mostly near the center. Home tiles are ordinary tiles that anybody may gather.

### 3.4 Ruins
Ruins lie on some tiles, level 2 only next to the Heartwood, level 1 farther out. Playing an **explore** card with a hero on the ruin:
- wakes its **guards** (they are on the tile, so there is a battle at the end of the round),
- drops its **loot** (materials and random items) on the tile, for whoever gathers it,
- adds **nodes** to the tile for the rest of the game,
- gives the explorer an **event** with two or more options (the immediate bonus).

Level 2 has stronger guards and better loot. A lone starting hero can beat level 1; level 2 is meant for two or more.

---

## 4. Board round

1. **Turns.** All active players secretly submit one card (or PASS); the turn resolves when all have. Passing ends your round.
2. **Coalition.** If a player holds the Heartwood, a Coalition pack marches on it, growing with the round number.
3. **Battles** on every tile with two or more sides.
4. **Win check:** +1 point for having a hero on the Heartwood.
5. **Production and gathering** (3.2).
6. **Recovery:** every hero regains its `regen`, wherever it stands; healing cards speed this up. A player with no heroes left gets a new starting hero of their class, with its basic items, at home.
7. The market's unsold cards are discarded and a new hand is dealt; everyone draws a new hand.

Items can be moved freely between your heroes and your stash at any time during step 1; this does not use up a turn.

## 5. Market
One deck of action cards, items and heroes. Buying needs a card that says so (Trade Caravan, Armory Writ, Call to the Banners...). An action card goes to your discard pile, an item to your stash, a hero to your home tile (without items). If several players pick the same card in one turn, they roll for it.

---

## 6. Combat

### 6.1 Who fights
All heroes of two sides on one tile. With three or more sides, the latest arrivals fight first and the winner faces the next, the earliest arrival last. Neutral creatures on a tile are one side, commanded by a randomly chosen player other than the opponent.

### 6.2 Combat round
1. Every hero gets a secret order: one action of its own or of an item, **retreat**, or wait. Some items allow a second action.
2. Heroes act from the highest initiative to the lowest; on a tie the defenders first, then whoever arrived first. An order is revealed when the hero acts, is attacked, or steps in for an attacked hero.
3. At the end of the round effects tick and fade (6.5).

There is no round cap: the battle ends when one side is dead or gone. From the 4th round on a hero may retreat to an adjacent tile without enemies, on its turn.

### 6.3 Actions
- **Hit chance** is a wheel of *hit fields : blank fields*. "6:4" hits 6 times in 10. An action without a wheel always works. Every target gets its own wheel, and so does every effect with its own chance.
- **Reactions** (guard, parry, retaliation, shields) hold for the whole round, even before the hero's own turn. They are used, and cost their item a use, the moment the hero or its ward is attacked.
- **Guard:** the guard becomes the target of attacks on its ward. **Parry:** an attack that hits does nothing. **Retaliation:** the attacker takes damage.
- If everyone an attack was aimed at is gone, it strikes another enemy.

### 6.4 Damage and durability
1. Damage = base, plus Strength, doubled if fire meets oil.
2. Defense points are lost first.
3. If the rest would kill the hero, one of its items **must** take the whole hit and loses 1 use. The defender chooses which. The attack's effects still apply **[DEFAULT]**.
4. Without a usable item, the hero dies.

Using an item also costs 1 use. At 0 uses an item is broken: no actions, no bonuses, cannot take hits, until repaired. Outside battle only repair cards mend items, never waiting: the card mends one item completely and costs what the item's `[Repair]` table says (a Hammer: 2 wood, 1 metal). Utilities are consumables and cannot be repaired. Toolboxes and duct tape restore a few uses during a battle.

### 6.5 Effects
At most 5 points each; cleared when the battle ends.

| Effect | While it lasts | End of round |
|---|---|---|
| Bleeding | | lose 1 HP per point |
| Infection | | lose 1 HP per point, then +1 point |
| Oily | +1 blank field per point on own attacks; fire deals double and removes it | |
| Marked | -2 blank fields on attacks against the hero | -1 |
| Strength | +1 damage per point | -1 (Pyromaniac -2) |
| Defense | lost instead of HP | removed |
| Stunned | +1 blank field per point on own attacks | -1 |
| Daze | -1 initiative per point | -1 |
| Curse of the Shattered Mirror | +2 blank fields on own attacks | -1 |
| Regeneration | | heal 1 HP per point, then -1 |

Bleeding and infection are not hits: neither Defense nor items stop them. Regeneration heals before they hurt.

## 7. Heroes and items

A hero has HP, initiative, regen and two actions, and carries one **Primary**, one **Secondary**, one **Armor** and three **Utility** items. Some items only fit one class. Classes: Plague Doctor, Paladin, Pyromaniac, Berserk, Rogue, Blood Occultist; the numbers are in `assets/hero_cards/cards/` and `assets/item_cards/cards/`. Each player picks the class of their first hero in the lobby; it starts with a primary, a secondary, an armor and two utilities.

The Paladin resists bleeding: each time an attack would make it bleed, the bleeding needs its own wheel, the attack's plus 2 blank fields.

**Blood Occultist [DEFAULT]:** *Blood Price* (lose 2 HP, 5:3 for 3 bleeding) feeds *Hemorrhage* (2 damage per point of bleeding, healing half of it).

## 8. Cards and decks
Starting decks have 12 cards, at least four of them movement and two of them Field Repairs. Cards that gather a tile or add a node to it need it free of enemies. Five cards are drawn per round and the rest of the hand is discarded at its end. Stored cards are kept between rounds. Effect keys are listed in `assets/README.md`.

## 9. Factions

| Faction | AP | Trait |
|---|---|---|
| Cat Republic | 1 | Strong AP and draw cards. Every battle fought and every hero hired adds a Propaganda Pamphlet to the deck |
| Mole Guild | 3 | +1 metal from every tile with a metal node, longer marches, early steel |
| Greedy Raccoons | 2 | +1 salt from every tile gathered; salt buys AP, mercenaries and everything else |
| Zombie Fungus | 3 | Raises cheap foragers to gather many tiles at once; +3 food per battle |

---

## 11. UI

### 11.1 Views
**Overview** (hub), **Map**, **Heroes** (every hero's board, and your stash), **Market**, **Deck**, **Combat Codex** (rules, effects, classes) and **Battle** (automatic). Labels on the map show what lies on every tile; clicking a tile shows its production, ruin, guards and loot.

**Battle:** your heroes' boards on the left, the enemy's on the right, each in the order they act, with their order cards between them (face down until revealed). Pick an action card from your hand, then click the flashing boards to choose targets. The attacker spins the wheels; the strike applies once they stop. When a hit would kill a hero, its owner clicks the item that takes it.

### 11.2 Camera & input
- Zoom with scroll / pinch; **hold left-click + drag** to pan (touch: one-finger drag on non-interactive area).
- Touchscreen-friendly large hit areas everywhere.

### 11.3 Highlighting & feedback
- **All clickable elements are highlighted.**
- When only certain targets are valid, they **flash with a subtle animated border**: e.g. after selecting a movement card, only your own heroes flash; after selecting a hero, only tiles within reach flash.
- Invalid click → small round notification from the top: `This action is invalid — <Explanation>`.

### 11.4 Info bar & notifications
- Persistent bar: `<MaterialIcon>25+10` for **AP, Food, Wood, Metal, Steel, Salt** and **Cards Draw per turn** (stored + income).
- **Quick notification system:** small round window sliding from the top of the screen, used for: "you are the last player to move", "this action is invalid — <explanation>", "error — <reason>".

### 11.5 Animations
- Scale all animation timings by `animation_speed`.
- Round end: camera → Deck view → hand onto discard pile → draw cards one by one.
- Market purchase: card flies from market to discard pile / stash.
- View switching: smooth camera unzoom/pan/zoom.
