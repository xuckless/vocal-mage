//! What Pocket TTS needs on top of the `ptts` crate: its config, text rules and precomputed voices.
//!
//! The config, the text rules and the voice-state layout follow Kyutai's pocket-tts, MIT License, Copyright Kyutai:
//! <https://github.com/kyutai-labs/pocket-tts> at 04646ed (`pocket_tts/config/<language>.yaml`,
//! `rust/src/{config,weights,model,text}.rs`).
//!
//! `ptts` reads the weights as they are. It only lacks a config (the checkpoints ship none) and a loader for the voice
//! files, which are not embeddings but the flow LM's attention cache after the voice prompt.

use super::{Result, State, failed};
use ptts::transformer::{LayerAttentionState, StreamingMHAState, StreamingTransformerState};
use ptts::tts_model::TTSConfig;
use std::path::Path;
use xn::{CpuDevice, TypedTensor};

/// One config for every language: their yaml files differ only in weights and text rules. `transformer_context` and
/// the other names are those of `ptts`; `eos_threshold` is pocket-tts's `DEFAULT_EOS_THRESHOLD`.
pub(super) const CONFIG: &str = r#"{
    "flow_lm": {"d_model": 1024, "num_heads": 16, "num_layers": 6, "dim_feedforward": 4096, "max_period": 10000,
                "n_bins": 4000, "lut_dim": 1024, "flow_dim": 512, "flow_depth": 6, "ldim": 32},
    "mimi": {"channels": 1, "sample_rate": 24000, "frame_rate": 12.5, "dimension": 512, "quantizer_dimension": 32,
             "quantizer_output_dimension": 512, "n_filters": 64, "n_residual_layers": 1, "ratios": [6, 5, 4],
             "kernel_size": 7, "last_kernel_size": 3, "residual_kernel_size": 3, "dilation_base": 2, "compress": 2,
             "transformer_d_model": 512, "transformer_num_heads": 8, "transformer_num_layers": 2,
             "transformer_layer_scale": 0.01, "transformer_context": 250, "transformer_max_period": 10000,
             "transformer_dim_feedforward": 2048, "inner_dim": 32},
    "lsd_decode_steps": 1,
    "eos_threshold": -4.0
}"#;

/// Characters rewritten before tokenizing, because the training data lacks them.
pub(super) type Rewrites = &'static [(char, &'static str)];

const APOSTROPHES: [(char, &str); 2] = [('’', "'"), ('‘', "'")];

macro_rules! rewrites {
    ($($extra:expr),*) => {
        &[APOSTROPHES[0], APOSTROPHES[1], ('"', ""), ('“', ""), ('”', ""), ('„', ""), ('«', ""), ('»', ""),
          ('(', ""), (')', ""), ('[', ""), (']', ""), ('–', ","), $($extra),*]
    };
}

/// The languages Kyutai publishes a model for.
pub(super) const LANGUAGES: &[(&str, Rewrites)] = &[
    ("de", rewrites![(';', ","), ('—', ",")]),
    ("en", &[APOSTROPHES[0], APOSTROPHES[1], ('“', "\""), ('”', "\"")]),
    ("es", rewrites![('¡', ""), ('¿', "")]),
    ("fr", rewrites![(';', ","), (':', ",")]),
    ("it", rewrites![]),
    ("nl", rewrites![]),
    ("pt", rewrites![]),
];

/// Reads a `voices/<id>.safetensors`: per layer, `cache` `[2 (key, value), 1, time, heads, width]` and the number of
/// positions filled, `offset`.
pub(super) fn load_voice(config: &TTSConfig, path: &Path) -> Result<State> {
    let tensors = xn::safetensors::load_from_file(path, &CpuDevice).map_err(failed)?;
    let flow = &config.flow_lm;
    let (heads, width) = (flow.num_heads, flow.d_model / flow.num_heads);
    let layers = (0..flow.num_layers).map(|layer| {
        let module = format!("transformer.layers.{layer}.self_attn");
        let wrong = || failed(format!("{}: {module} is not a voice state of this model", path.display()));
        let Some(TypedTensor::F32(cache)) = tensors.get(&format!("{module}/cache")) else { return Err(wrong()) };
        let &[2, 1, capacity, h, w] = cache.dims() else { return Err(wrong()) };
        let used = match tensors.get(&format!("{module}/offset")) {
            Some(TypedTensor::I64(offset)) => offset.to_vec().map_err(failed)?.first().map(|&n| n as usize),
            _ => None,
        };
        let used = used.unwrap_or(capacity);
        if (h, w) != (heads, width) || used > capacity {
            return Err(wrong());
        }
        let side = |index: usize| {
            cache.narrow(0, index..index + 1)?.narrow(2, 0..used)?.contiguous()?.reshape((1, used, heads, width))
        };
        Ok(LayerAttentionState::FlowLm(StreamingMHAState {
            k_cache: side(0).map_err(failed)?,
            v_cache: side(1).map_err(failed)?,
            current_end: used,
            ring: None,
        }))
    });
    Ok(StreamingTransformerState { layer_states: layers.collect::<Result<_>>()? })
}
