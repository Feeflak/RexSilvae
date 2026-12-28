//! Client presentation settings from `assets/ui/config.toml`. Every field has a
//! default, so the file may list only what you want to change.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub hand: HandUi,
    pub market: TableUi,
    pub deck: TableUi,
    pub army: ArmyUi,
    pub camera: CameraUi,
    pub animation: AnimationUi,
    pub notifications: NotificationUi,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandUi {
    /// Size of a hand card (1.0 = one table card seen from 1 unit away).
    pub card_scale: f32,
    /// Extra scale while the mouse is over a card.
    pub hover_scale: f32,
    /// How far a hovered card rises.
    pub hover_lift: f32,
    /// Horizontal gap between cards (shrinks automatically for big hands).
    pub spacing: f32,
    /// Fan tilt per card in degrees.
    pub fan_degrees: f32,
    /// Vertical position: more negative hides more of the cards.
    pub height: f32,
    pub stored_card_scale: f32,
    pub stored_hover_scale: f32,
}

impl Default for HandUi {
    fn default() -> Self {
        Self {
            card_scale: 0.42,
            hover_scale: 1.3,
            hover_lift: 0.42,
            spacing: 0.48,
            fan_degrees: 3.2,
            height: -1.24,
            stored_card_scale: 0.36,
            stored_hover_scale: 1.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableUi {
    /// Extra scale of a hovered table card.
    pub hover_scale: f32,
    /// How far a hovered card rises toward the camera.
    pub hover_lift: f32,
    /// Distance between card centres in a row (in card widths).
    pub card_spacing: f32,
    /// Distance between rows (in world units).
    pub row_spacing: f32,
}

impl Default for TableUi {
    fn default() -> Self {
        Self { hover_scale: 1.25, hover_lift: 0.6, card_spacing: 1.18, row_spacing: 2.15 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmyUi {
    pub hover_scale: f32,
    pub hover_lift: f32,
    /// How much of each stacked unit card stays visible (its stats strip).
    pub cascade: f32,
    /// Maximum width of a row of army plates.
    pub row_width: f32,
}

impl Default for ArmyUi {
    fn default() -> Self {
        Self { hover_scale: 1.4, hover_lift: 0.8, cascade: 0.22, row_width: 20.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraUi {
    pub map_distance: f32,
    pub market_distance: f32,
    pub deck_distance: f32,
    pub army_distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    /// Drag-pan sensitivity.
    pub pan_speed: f32,
    /// Wheel / pinch zoom sensitivity.
    pub zoom_speed: f32,
    /// Seconds-ish multiplier for view transitions (higher = slower).
    pub transition_time: f32,
}

impl Default for CameraUi {
    fn default() -> Self {
        Self {
            map_distance: 13.0,
            market_distance: 9.5,
            deck_distance: 11.0,
            army_distance: 12.0,
            min_distance: 4.0,
            max_distance: 28.0,
            pan_speed: 1.0,
            zoom_speed: 1.0,
            transition_time: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationUi {
    /// Base speed multiplier (the in-game +/- buttons adjust it further).
    pub speed: f32,
    /// Seconds between cards when a new hand is dealt.
    pub deal_interval: f32,
    /// Seconds the camera lingers on the deck after a round ends.
    pub round_end_deck_seconds: f32,
    /// Seconds for a tile flip.
    pub tile_flip_seconds: f32,
    /// How quickly hovered cards move (higher = snappier).
    pub hover_speed: f32,
}

impl Default for AnimationUi {
    fn default() -> Self {
        Self { speed: 1.0, deal_interval: 0.28, round_end_deck_seconds: 2.6, tile_flip_seconds: 1.1, hover_speed: 12.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationUi {
    pub max_visible: usize,
    pub info_seconds: f32,
    pub warning_seconds: f32,
    pub error_seconds: f32,
    /// Show "X played Y" messages for other players.
    pub show_other_players: bool,
}

impl Default for NotificationUi {
    fn default() -> Self {
        Self { max_visible: 6, info_seconds: 3.5, warning_seconds: 5.0, error_seconds: 6.0, show_other_players: true }
    }
}
