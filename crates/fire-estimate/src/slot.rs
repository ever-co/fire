// SPDX-License-Identifier: Apache-2.0
//! The cost model of each slot (spec F06, D-F06-64): one function from a slot to how its memory is
//! planned, which figure is estimated and from which coefficient of the prior table.
//!
//! This is the table of D-F06-64 and nothing more. It is chosen by the slot, never by the engine,
//! and it holds no number: every figure it names is a row of the release's prior table, every size
//! a term of a model entry or an engine article.

use fire_types::kb::bench::TestKind;
use fire_types::kb::{PriorCoefficient, Slot};

/// How a slot's memory is planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// `text`: weights, cache, state and buffers, the context grown to what fits, split between a
    /// card and main memory where it must be (D-F06-12, D-F06-13).
    Grows,
    /// `embeddings`, `rerank`: as text, at a fixed context, never split (D-F06-65).
    Fixed,
    /// `realtime`: at a fixed context, with the model's working set beside it.
    FixedWithWorkingSet,
    /// `stt`, `tts`, `image`, `video`: weights, buffers and a working set, whole on the best
    /// device (D-F06-67).
    Held,
}

/// The cost model of one slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotCost {
    /// How its memory is planned.
    pub memory: Memory,
    /// The figure estimated and measured first: its tuning's metric (D-F06-73). `None`: the slot
    /// has none in this milestone (`realtime`).
    pub metric: Option<TestKind>,
    /// The prior coefficient the figure is estimated from. `None` for `text`, whose speed is the
    /// bandwidth arithmetic of D-F06-15, and for a slot with no figure.
    pub coefficient: Option<PriorCoefficient>,
    /// The coefficient of a second figure estimated beside the first: the first audio of an
    /// answer, beside `tts_rtf`.
    pub beside: Option<PriorCoefficient>,
}

/// The cost model of `slot` (D-F06-64).
pub const fn cost_of(slot: Slot) -> SlotCost {
    match slot {
        Slot::Text => SlotCost {
            memory: Memory::Grows,
            metric: Some(TestKind::Tg),
            coefficient: None,
            beside: None,
        },
        Slot::Embeddings | Slot::Rerank => SlotCost {
            memory: Memory::Fixed,
            metric: Some(TestKind::EmbTps),
            coefficient: Some(PriorCoefficient::PpReferenceTps),
            beside: None,
        },
        Slot::Stt => SlotCost {
            memory: Memory::Held,
            metric: Some(TestKind::AsrRtf),
            coefficient: Some(PriorCoefficient::AsrRtfReference),
            beside: None,
        },
        Slot::Tts => SlotCost {
            memory: Memory::Held,
            metric: Some(TestKind::TtsRtf),
            coefficient: Some(PriorCoefficient::TtsRtfReference),
            beside: Some(PriorCoefficient::TtsTtfaReferenceMs),
        },
        Slot::Image => SlotCost {
            memory: Memory::Held,
            metric: Some(TestKind::ImgS),
            coefficient: Some(PriorCoefficient::ImgSReference),
            beside: None,
        },
        Slot::Video => SlotCost {
            memory: Memory::Held,
            metric: Some(TestKind::VidS),
            coefficient: Some(PriorCoefficient::VidSReference),
            beside: None,
        },
        Slot::Realtime => SlotCost {
            memory: Memory::FixedWithWorkingSet,
            metric: None,
            coefficient: None,
            beside: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_has_one_cost_model_and_its_figure_runs_the_way_its_kind_says() {
        for slot in [
            Slot::Text,
            Slot::Embeddings,
            Slot::Rerank,
            Slot::Stt,
            Slot::Tts,
            Slot::Image,
            Slot::Video,
            Slot::Realtime,
        ] {
            let cost = cost_of(slot);
            match slot {
                Slot::Text => assert_eq!(cost.memory, Memory::Grows),
                Slot::Embeddings | Slot::Rerank => {
                    assert_eq!(cost.memory, Memory::Fixed);
                    assert!(cost.metric.is_some_and(TestKind::higher_is_better));
                }
                Slot::Realtime => assert_eq!(cost.metric, None),
                _ => {
                    assert_eq!(cost.memory, Memory::Held);
                    assert!(cost.metric.is_some_and(|metric| !metric.higher_is_better()));
                }
            }
        }
        assert_eq!(
            cost_of(Slot::Tts).beside,
            Some(PriorCoefficient::TtsTtfaReferenceMs)
        );
    }
}
