//! Original notices for the character and its optional providers, speech and decision models.
pub const ENTRIES: &[(&str, &str, &str)] = &[
    (
        "Fiote lynx character",
        "Lince contributors",
        concat!(
            include_str!("../../../institute/assets/characters/fiote/CREDITS.txt"),
            "\n",
            include_str!("../../../institute/assets/characters/fiote/LICENSE")
        ),
    ),
    (
        "agent-client-protocol",
        "Agent Client Protocol Rust SDK contributors",
        include_str!("../licenses/agent-client-protocol-Apache-2.0.txt"),
    ),
    (
        "rmcp",
        "Model Context Protocol Rust SDK contributors",
        include_str!("../licenses/rmcp-Apache-2.0.txt"),
    ),
    (
        "openidconnect",
        "Ramos Bugs and contributors",
        include_str!("../licenses/openidconnect-MIT.txt"),
    ),
    (
        "eventsource-stream",
        "Julian Popescu and contributors",
        include_str!("../licenses/eventsource-stream-MIT.txt"),
    ),
    (
        "jcode Retry-After",
        "Jeremy Huang",
        include_str!("../licenses/jcode-MIT.txt"),
    ),
    (
        "Argon2",
        "RustCrypto developers",
        include_str!("../licenses/argon2-MIT.txt"),
    ),
    (
        "ChaCha20Poly1305",
        "RustCrypto developers",
        include_str!("../licenses/chacha20poly1305-MIT.txt"),
    ),
    (
        "Schemars",
        "Graham Esau and contributors",
        include_str!("../licenses/schemars-MIT.txt"),
    ),
    (
        "reqwest",
        "Sean McArthur and contributors",
        include_str!("../licenses/reqwest-MIT.txt"),
    ),
    (
        "genai",
        "Jeremy Chone",
        include_str!("../licenses/genai-MIT.txt"),
    ),
    (
        "resvg",
        "Yevhenii Reizner and contributors",
        include_str!("../licenses/resvg-MIT.txt"),
    ),
    (
        "image",
        "The image-rs developers",
        include_str!("../licenses/image-MIT.txt"),
    ),
    (
        "glam",
        "The glam developers",
        include_str!("../licenses/glam-LICENSE-MIT"),
    ),
    (
        "gltf",
        "The glTF-RS developers",
        include_str!("../licenses/gltf-LICENSE-MIT"),
    ),
    (
        "Candle and Laya Rust inference",
        "Hugging Face Candle and Enzo Lombardi/Laya contributors",
        include_str!("../../vendor/laya/LICENSE"),
    ),
    (
        "Qwen3 model weights",
        "Qwen Team, Alibaba Cloud",
        include_str!("../../fiote/assets/decision/LICENSE-Qwen-Apache-2.0.txt"),
    ),
    (
        "English NLI model weights",
        "Moritz Laurer",
        include_str!("../../fiote/assets/decision/LICENSE-NLI-MIT.txt"),
    ),
    (
        "Decision model provenance",
        "Lince adaptations and upstream sources",
        include_str!("../../fiote/assets/decision/CREDITS.txt"),
    ),
    (
        "Kokoro-82M English voice",
        "Studio Ransom and hexgrad",
        include_str!("../../fiote/assets/kokoro/LICENSE-Apache-2.0.txt"),
    ),
    (
        "Kokoro provenance",
        "Studio Ransom and hexgrad",
        include_str!("../../fiote/assets/kokoro/NOTICE"),
    ),
    (
        "misaki pronunciation lexicon",
        "hexgrad",
        include_str!("../../fiote/assets/kokoro/LICENSE-misaki-MIT.txt"),
    ),
    (
        "Wake feature models",
        "Google Research and openWakeWord contributors",
        include_str!("../../fiote/assets/wake/LICENSE-Feature-Models-Apache-2.0.txt"),
    ),
    (
        "Wake feature model provenance",
        "Google Research, openWakeWord and Lince contributors",
        include_str!("../../fiote/assets/wake/FEATURE-MODELS-NOTICE.txt"),
    ),
    (
        "tract Rust ONNX inference",
        "Sonos and contributors",
        include_str!("../../fiote/assets/wake/LICENSE-tract-MIT.txt"),
    ),
    (
        "Rustpotter reference comparison",
        "Miguel Álvarez Díez and contributors",
        include_str!("../../fiote/assets/wake/LICENSE-Rustpotter-Apache-2.0.txt"),
    ),
    (
        "Rustpotter provenance and changes",
        "Rustpotter and Lince contributors",
        include_str!("../../fiote/assets/wake/RUSTPOTTER-NOTICE.txt"),
    ),
    (
        "RustFFT",
        "RustFFT contributors",
        include_str!("../../fiote/assets/wake/LICENSE-RustFFT-MIT.txt"),
    ),
];
