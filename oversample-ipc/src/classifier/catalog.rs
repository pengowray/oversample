//! The model files BirdNET, BattyBirdNET, Perch 2.0 and BirdNET+ V3.0 need:
//! where to download them, their size and SHA-256, and the attribution to show
//! with results. Also the files of the denoiser and of the source layers
//! overlay, which are downloaded and kept the same way.
//!
//! The URLs name a fixed Hugging Face revision, or a Zenodo record version
//! (BirdNET+ V3.0), so a file never changes under the same name. Both send
//! CORS headers, so the browser can fetch the files directly. Nothing here is bundled with the app: files are downloaded when the
//! user asks, then kept (OPFS in the browser, the app data folder in Tauri).

use super::{BatRegion, BatScope, Method, ModelPart};

/// What a file is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    /// BirdNET V2.4 with an embeddings output; used by both methods.
    Backbone,
    /// BirdNET's 6,522 labels, in the order of the backbone's logits.
    BirdNetLabels,
    /// A BattyBirdNET regional head.
    BatHead(BatRegion),
    /// The labels of a regional head, in the order of its outputs.
    BatLabels(BatRegion),
    /// Perch 2.0's embedding part, for tract: 5 s at 32 kHz in, the embedding and
    /// the spatial embedding (the classifier's input) out.
    PerchEmbedding,
    /// Perch 2.0's classifier for its 14,795 classes, as int8 prototypes (format
    /// in the file's model card).
    PerchClassifier,
    /// Perch 2.0's class names (one header line, then one per class), in the
    /// order of the classifier's outputs.
    PerchLabels,
    /// BirdNET+ V3.0, the pruned float16 file as published: 3 s at 32 kHz in,
    /// 11,725 confidences and a 1,280-value embedding out. Its labels are not
    /// downloaded: a trimmed copy is served with the app
    /// ([`BIRDNET_V3_LABELS_ASSET`]).
    BirdNetV3,
    /// The BirdNET+ Geomodel: latitude, longitude and week in, a 0 to 1
    /// occurrence score for each of its 14,082 species out. Used to mark birds
    /// not expected at a recording's place and time.
    Geomodel,
    /// The Geomodel's species, one per line in output order: species code (an
    /// eBird code for birds, a number for others), scientific name, English
    /// name, tab-separated.
    GeomodelLabels,
    /// The learned denoiser for bat and bird recordings: STFT features in, a
    /// gain for every bin out. Not a classifier; it has its own worker
    /// (`src/denoise.rs`).
    Denoiser,
    /// BirdBox's Just-Bird box detector, as BirdBox's all-in-one demo graph
    /// (audio in, boxes out). The worker cuts the network out of it in
    /// memory and makes the image and the boxes itself.
    JustBird,
    /// The source layers network (the Spectrogram view menu's "Source layers
    /// (beta)"): audio in, three pictures out. Run with onnxruntime-web in
    /// workers of its own (`src/source_layers/`), never by tract, so it has
    /// no [`ModelPart`].
    SourceLayers,
    /// Beat This!, small: mel bands in, beats and first beats of a bar out. Run
    /// by the BirdNET worker as a [`SoundModel`](crate::sound_models::SoundModel),
    /// outside its two slots.
    Beats,
}

/// One downloadable file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// The name it is stored under. Unique; also the key for download status.
    pub id: &'static str,
    pub url: &'static str,
    /// Size in bytes.
    pub size: u64,
    /// SHA-256, lowercase hex.
    pub sha256: &'static str,
    pub kind: FileKind,
}

impl ModelFile {
    /// What the worker builds from this file; `None` for label lists.
    pub fn part(&self) -> Option<ModelPart> {
        match self.kind {
            FileKind::Backbone => Some(ModelPart::Backbone),
            FileKind::BatHead(_) => Some(ModelPart::BatHead),
            FileKind::PerchEmbedding => Some(ModelPart::PerchEmbedding),
            FileKind::PerchClassifier => Some(ModelPart::PerchClassifier),
            FileKind::BirdNetV3 => Some(ModelPart::BirdNetV3),
            FileKind::Denoiser => Some(ModelPart::Denoiser),
            FileKind::JustBird => Some(ModelPart::JustBird),
            // Run on its own, outside the worker's two slots.
            FileKind::Geomodel => None,
            // Run by onnxruntime-web, not by the model worker.
            FileKind::SourceLayers => None,
            FileKind::Beats => None,
            FileKind::BirdNetLabels
            | FileKind::BatLabels(_)
            | FileKind::PerchLabels
            | FileKind::GeomodelLabels => None,
        }
    }

    /// True for Perch's files.
    pub fn is_perch(&self) -> bool {
        matches!(
            self.kind,
            FileKind::PerchEmbedding | FileKind::PerchClassifier | FileKind::PerchLabels
        )
    }
}

const BATTY_REV: &str = "f685d7f7de1805ef83f71ffaad7440a8f40b4e10";
const BIRDNET_REV: &str = "883825b65a370caff2974e02f31a15b02104ef0f";
/// The revision of huggingface.co/pengowray/perch-v2-tract: Google's Perch 2.0
/// split for tract by `research/perch-bench` (see `research/perch.md`). For
/// Perch's attribution, once it can be run.
pub const PERCH_REVISION: &str = "f378e7f4f98ce6298091e5e1768ec6d73466be89";
/// The revision of Perch's label list (huggingface.co/cgeorgiaw/Perch).
pub const PERCH_LABELS_REVISION: &str = "c3c3c816976a6c1bb75140b8fbaef7397a6f708f";
/// The revision of huggingface.co/tphakala/BirdNET-Geomodel (BirdNET+ Geomodel
/// v3.0.4 from birdnet-team/geomodel, Apache 2.0).
pub const GEOMODEL_REVISION: &str = "e4a58d521af276de0c69a9cf8348d431e97854e3";

/// The denoiser for bat and bird recordings (v2), from the
/// `batchi-noisier2noise` project. The weights are kept out of the app and its
/// repository, and downloaded when asked for.
pub const DENOISER: ModelFile = ModelFile {
    id: "oversample-denoise-v2.onnx",
    url: "https://huggingface.co/pengowray/oversample-denoise/resolve/051830ad31679ff5825fff801d8c0b57a98e6bcd/oversample-denoise-v2.onnx",
    size: 263_936,
    sha256: "8f6f6e864409cfc83c5f4844d882dbd7c396053b16e172405a0c8e27fe4a066a",
    kind: FileKind::Denoiser,
};

/// The denoiser before v2, trained on bat recordings only. No longer used:
/// the app deletes it from the device when it finds it (see
/// [`RETIRED_FILES`]).
pub const DENOISER_V1: ModelFile = ModelFile {
    id: "oversample-bat-denoise-v1.onnx",
    url: "https://huggingface.co/pengowray/oversample-bat-denoise/resolve/bb824d1c2431ab3cb9f422751350faddfd590dfc/oversample-bat-denoise-v1.onnx",
    size: 263_936,
    sha256: "87799f99479976887030e1d962c8a8c40b4e994777c8aee7fdfac2cd9567326d",
    kind: FileKind::Denoiser,
};

/// Where the source layers model is downloaded from, pinned to the Hugging
/// Face commit that holds the file.
pub const SOURCE_LAYERS_URL: &str = "https://huggingface.co/pengowray/oversample-source-layers/resolve/4d2b7c323304662fc4aaea0b176d8a0eed085179/oversample-source-layers-v1.onnx";

/// The source layers network (v1), from `batchi-extras/synth-scenes`
/// (`app/export.py` there). Offered in desktop web browsers only, and
/// downloaded when the user turns "Source layers (beta)" on.
pub const SOURCE_LAYERS: ModelFile = ModelFile {
    id: "oversample-source-layers-v1.onnx",
    url: SOURCE_LAYERS_URL,
    size: 55_378_485,
    sha256: "fe3e23eedabf1d9c50be05cf2d93acd92c30de1348c6c6e6f690117838d2d212",
    kind: FileKind::SourceLayers,
};

/// The beat model: the small version of Beat This! by the Institute of
/// Computational Perception, JKU Linz (MIT), as ONNX with 16-bit weights
/// (`research/small-models/beat_app.py`). Downloaded when the user asks for it.
pub const BEATS: ModelFile = ModelFile {
    id: "beat-this-small-fp16.onnx",
    url: "https://huggingface.co/pengowray/oversample-beats/resolve/main/beat-this-small-fp16.onnx",
    size: 5_793_595,
    sha256: "7886d955b7d0dc9e721227509e3a2cf90413420d751aa225bf6e91c51935ab38",
    kind: FileKind::Beats,
};

/// Whether [`BEATS`] has been uploaded. While this is false the app offers it on
/// localhost only. After the upload, put the commit in place of `main` in the
/// address and set this to true.
pub const BEATS_UPLOADED: bool = false;

/// Files that earlier versions of the app downloaded and that nothing uses
/// now. They are not in [`all_files`], so they are never downloaded, read or
/// listed; the app only deletes them ([`retired_file_by_id`]).
pub const RETIRED_FILES: [&ModelFile; 1] = [&DENOISER_V1];

pub const GEOMODEL: ModelFile = ModelFile {
    id: "birdnet-geomodel-v3.0.4-fp32-b1.onnx",
    url: "https://huggingface.co/tphakala/BirdNET-Geomodel/resolve/e4a58d521af276de0c69a9cf8348d431e97854e3/birdnet-geomodel-v3.0.4-fp32-b1.onnx",
    size: 15_503_473,
    sha256: "0de81d222c23dcb6fa428e958b4dac978783191357e01b7268a103fc6f08e61a",
    kind: FileKind::Geomodel,
};

pub const GEOMODEL_LABELS: ModelFile = ModelFile {
    id: "birdnet-geomodel-v3.0.4-labels.txt",
    url: "https://huggingface.co/tphakala/BirdNET-Geomodel/resolve/e4a58d521af276de0c69a9cf8348d431e97854e3/BirdNET%2B_Geomodel_V3.0.4_Global_14K_Labels.txt",
    size: 671_823,
    sha256: "8250b457e45d43fc3e77b5cbd06a1d311baf585ab9c51ed8d42e011d98534835",
    kind: FileKind::GeomodelLabels,
};

/// The location list's files, shared by every method; "Delete model" leaves them.
pub const GEOMODEL_FILES: [&ModelFile; 2] = [&GEOMODEL, &GEOMODEL_LABELS];

pub const PERCH_EMBEDDING: ModelFile = ModelFile {
    id: "perch_v2_embed.tract.onnx",
    url: "https://huggingface.co/pengowray/perch-v2-tract/resolve/f378e7f4f98ce6298091e5e1768ec6d73466be89/perch_v2_embed.tract.onnx",
    size: 44_718_343,
    sha256: "834e554388700e6671912446e250ae78db38b9d1e758ee06931b362e009fa472",
    kind: FileKind::PerchEmbedding,
};

pub const PERCH_CLASSIFIER: ModelFile = ModelFile {
    id: "perch_v2_head.int8.bin",
    url: "https://huggingface.co/pengowray/perch-v2-tract/resolve/f378e7f4f98ce6298091e5e1768ec6d73466be89/perch_v2_head.int8.bin",
    size: 91_433_120,
    sha256: "1e5500603a9a04c5ecc5c9669c09344a85af8f7c67664930062d78c91b9cbe25",
    kind: FileKind::PerchClassifier,
};

pub const PERCH_LABELS: ModelFile = ModelFile {
    id: "perch-v2-labels.csv",
    url: "https://huggingface.co/cgeorgiaw/Perch/resolve/c3c3c816976a6c1bb75140b8fbaef7397a6f708f/assets/labels.csv",
    size: 312_716,
    sha256: "e4d5c0397d8fb08bf90c6b13a34810af53504faad927e472fcc567793c9de057",
    kind: FileKind::PerchLabels,
};

/// Everything Perch needs, largest first.
pub const PERCH_FILES: [&ModelFile; 3] = [&PERCH_CLASSIFIER, &PERCH_EMBEDDING, &PERCH_LABELS];

/// BirdNET+ V3.0 (`BirdNET+_V3.0_Global_12K_FP16_pruned.onnx`), unchanged, from
/// Zenodo record 24362980, version 3.0.1 (Apache 2.0). Downloaded from a copy
/// on Hugging Face (pengowray/birdnet-plus-v3.0-pruned, pinned to a commit),
/// which sends `Access-Control-Allow-Origin: *`: Zenodo gave about 0.25 MB/s
/// (five minutes for the file) where Hugging Face gives several MB/s. Zenodo
/// also answers 403 to a request without a User-Agent. To serve the same
/// file from elsewhere, change only `url`: the size and SHA-256 stay. The worker converts its
/// float16 weights to float32 as it loads it (`research/birdnet-v3-bench`).
pub const BIRDNET_V3: ModelFile = ModelFile {
    id: "birdnet-v3.0-global-12k-fp16-pruned.onnx",
    url: "https://huggingface.co/pengowray/birdnet-plus-v3.0-pruned/resolve/034628824d8f0762c2b37c14825654693f83dbde/birdnet-v3.0-global-12k-fp16-pruned.onnx",
    size: 72_317_224,
    sha256: "feadeccc84feb021aeb9c51ec5288f6f5bd7065fe3773e2d48a69ea8a26b412a",
    kind: FileKind::BirdNetV3,
};

/// BirdBox's Just-Bird box detector, v2.1.0 (weights AGPL-3.0), unchanged:
/// the all-in-one graph of BirdBox's browser demo, from the repository at the
/// tag. raw.githubusercontent.com sends `Access-Control-Allow-Origin: *`; the
/// release asset (`Just-Bird_fp16.onnx`, 18,947,043 bytes) does not, so a
/// browser cannot fetch it. Both hold the same network
/// (`research/birdbox-bench/README.md`). To serve the release file from a
/// mirror instead, change `url`, `size` and `sha256`: the worker takes either.
/// The tag could be moved, so the SHA-256 is checked.
pub const JUST_BIRD: ModelFile = ModelFile {
    id: "birdbox-just-bird-v2.1.0-demo-fp16.onnx",
    url: "https://raw.githubusercontent.com/birdnet-team/BirdBox/v2.1.0/docs/models/Just-Bird_fp16.onnx",
    size: 21_150_203,
    sha256: "34b5720cb4fb65d5201d9e9d7cecd3b670d4838552d2a84a6843964407f7e057",
    kind: FileKind::JustBird,
};

/// BirdNET+ V3.0's labels, served next to the app (index.html copies it from
/// `research/birdnet-v3-bench/`): one line per class in output order,
/// tab-separated: BirdNET id, scientific name, English name (the scientific
/// name when there is none), taxon group. Made by `labels.py` there from the
/// record's `BirdNET+_V3.0_Global_12K_Labels.csv` (SHA-256 `88d97647...7640`).
pub const BIRDNET_V3_LABELS_ASSET: &str = "birdnet-v3-labels.tsv";

pub const BACKBONE: ModelFile = ModelFile {
    id: "birdnet-v2.4-embeddings-fp32.onnx",
    url: "https://huggingface.co/tphakala/BattyBirdNET-onnx/resolve/f685d7f7de1805ef83f71ffaad7440a8f40b4e10/birdnet-v2.4-embeddings-fp32.onnx",
    size: 66_932_350,
    sha256: "b6b8f24dc9c3d43f2deb14a6f2c7b5b233e7477b6baf1b52341291e714903fb0",
    kind: FileKind::Backbone,
};

pub const BIRDNET_LABELS: ModelFile = ModelFile {
    id: "birdnet-v2.4-labels.txt",
    url: "https://huggingface.co/tphakala/BirdNET-v2.4/resolve/883825b65a370caff2974e02f31a15b02104ef0f/labels.txt",
    size: 259_894,
    sha256: "487937b6ad132b8506215523209a87b86adc9dce8e5ed3048ce9268189dddd3d",
    kind: FileKind::BirdNetLabels,
};

macro_rules! region_files {
    ($( $region:ident, $stem:literal,
        $head_size:literal, $head_sha:literal,
        $labels_size:literal, $labels_sha:literal; )*) => {
        /// Regional heads, in [`BatRegion::ALL`] order.
        pub const BAT_HEADS: [ModelFile; 11] = [$(
            ModelFile {
                id: concat!("BattyBirdNET-", $stem, "_fp32.onnx"),
                url: concat!(
                    "https://huggingface.co/tphakala/BattyBirdNET-onnx/resolve/",
                    "f685d7f7de1805ef83f71ffaad7440a8f40b4e10",
                    "/fp32/BattyBirdNET-", $stem, "_fp32.onnx"
                ),
                size: $head_size,
                sha256: $head_sha,
                kind: FileKind::BatHead(BatRegion::$region),
            },
        )*];
        /// Regional label lists, in [`BatRegion::ALL`] order.
        pub const BAT_LABELS: [ModelFile; 11] = [$(
            ModelFile {
                id: concat!("BattyBirdNET-", $stem, "_Labels.txt"),
                url: concat!(
                    "https://huggingface.co/tphakala/BattyBirdNET-onnx/resolve/",
                    "f685d7f7de1805ef83f71ffaad7440a8f40b4e10",
                    "/labels/BattyBirdNET-", $stem, "_Labels.txt"
                ),
                size: $labels_size,
                sha256: $labels_sha,
                kind: FileKind::BatLabels(BatRegion::$region),
            },
        )*];
    };
}

region_files! {
    Bavaria, "Bavaria-256kHz",
        131827, "7ee3936621d180b9fe42f3732703339662b154135ce205f711797bca7daa44ea",
        966, "ff4a3f9a351f202c8712c807c6bb8b29df0b1c75ddab48e543ec76a88a42715c";
    BavariaHigh, "Bavaria-256kHz-high",
        99026, "3d1d5bc174ed70bfc22a53439fe468a2a4aa317b755600d1e193cefbae307a30",
        904, "26bc12ecf6c5ca9ce8837cd1bebe6e1cb2ce95f0261355a827383c85a0dd9d96";
    Eu, "EU-256kHz",
        123626, "f316073482ab95f48d65ca76e8b2aaa572019b3d286ab07a68ba57cea52d12f7",
        1081, "9ad705d4bcd93040929a059854df968acebefee9f7513e97a558871c3997e65e";
    Scotland, "Scotland-256kHz",
        45725, "003e3da16d3607d52dd5c963d71eec89fdfd58224dccc02bc6a27d58d21cbd85",
        356, "3dc657a38f691c20f351fa19e36b9919927aec2e30dc32f61ae9fd9bb319331b";
    SouthWales, "SouthWales-256kHz",
        119526, "14534d34fc54b0bc267ba07a6eaddc10e360195b11d0c4b5f47460a4f1d5aea4",
        1072, "fc7ed8bd55c28b66cdcecc8d8acb8ea05850d9301aa65467fd5d192ee00e8214";
    Sweden, "Sweden-256kHz",
        94926, "85fe47431c275b5370e0c8d0aa9b049f54d32035f736afcec4ac5d62c1adb591",
        737, "c43042ebd458eed4cc7258fcd6526e0299a61e27146e3ca989300f696d1f2e02";
    Uk, "UK-256kHz",
        82625, "aa9d45a5e3e64b6c28a131d16a98346ee1095c2d4c9f4785e2ff1d5a6e4b27b6",
        649, "4cc63b7cfd0a8e4380857fc3f5d576e8ec48d80cbdc9060873abb20c4ef78740";
    Usa, "USA-256kHz",
        156427, "9230fb49c87b9953f311fa1d408eac8359a1c8761264204f51b796406bcfcc63",
        1222, "3cf597702b5f0f558b227df3a01648da7eb52cc632ec70a148fd159763ba4399";
    UsaEast, "USA-EAST-256kHz",
        94926, "403901ce25c3daecdbd4d83017da8ff54c802f0feb78fc66355677f5c8905241",
        663, "db88ade98f2680af786911f1de49e5c29425335bbbc814c4a40c1e71ef888713";
    UsaEastHigh, "USA-EAST-256kHz-high",
        70325, "cb3fd538fb8adc87f775fad4fe5f9b3e1f56e78c5c7acd9abed4da7034e39772",
        613, "438b01d917b3833f707cdf9e9d13f0b13eee2318ad23eeb34089b76b9f22e566";
    UsaWest, "USA-WEST-256kHz",
        115426, "d1d3573a379e9e8561a66dc27ab768342d7d3823268440ec9ab624b8fb4640fa",
        867, "f01a993b749f455636de5811e6ab9de96537f05dc191ec1919acf4365a6e6386";
}

fn region_index(region: BatRegion) -> usize {
    BatRegion::ALL
        .iter()
        .position(|r| *r == region)
        .expect("every region is in ALL")
}

/// The head for `region`.
pub fn bat_head(region: BatRegion) -> &'static ModelFile {
    &BAT_HEADS[region_index(region)]
}

/// The label list for `region`'s head.
pub fn bat_labels(region: BatRegion) -> &'static ModelFile {
    &BAT_LABELS[region_index(region)]
}

/// What the worker's head slot is called while it holds every regional head
/// ([`BatScope::All`]). Not a file.
pub const ALL_BAT_HEADS_KEY: &str = "BattyBirdNET-all-regions";

/// The heads `scope` scores with, in [`BatRegion::ALL`] order.
pub fn bat_heads(scope: BatScope) -> Vec<&'static ModelFile> {
    scope.regions().into_iter().map(bat_head).collect()
}

/// The label lists of [`bat_heads`], in the same order.
pub fn bat_label_files(scope: BatScope) -> Vec<&'static ModelFile> {
    scope.regions().into_iter().map(bat_labels).collect()
}

/// What to run: BirdNET, BattyBirdNET with one region's head or all of them,
/// or Perch 2.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelChoice {
    BirdNet,
    Bats(BatScope),
    Perch,
    BirdNetV3,
}

impl ModelChoice {
    pub fn method(self) -> Method {
        match self {
            ModelChoice::BirdNet => Method::BirdNet,
            ModelChoice::Bats(_) => Method::Bats,
            ModelChoice::Perch => Method::Perch,
            ModelChoice::BirdNetV3 => Method::BirdNetV3,
        }
    }

    /// Every file a run needs: the audio model, then the rest.
    pub fn files(self) -> Vec<&'static ModelFile> {
        match self {
            ModelChoice::BirdNet => vec![&BACKBONE, &BIRDNET_LABELS],
            ModelChoice::Bats(scope) => std::iter::once(&BACKBONE)
                .chain(bat_heads(scope))
                .chain(bat_label_files(scope))
                .collect(),
            ModelChoice::Perch => PERCH_FILES.to_vec(),
            ModelChoice::BirdNetV3 => vec![&BIRDNET_V3],
        }
    }
}

/// Every file in the catalog.
pub fn all_files() -> impl Iterator<Item = &'static ModelFile> {
    birdnet_files()
        .chain(PERCH_FILES)
        .chain(std::iter::once(&BIRDNET_V3))
        .chain(std::iter::once(&JUST_BIRD))
        .chain(GEOMODEL_FILES)
        .chain(std::iter::once(&DENOISER))
        .chain(std::iter::once(&SOURCE_LAYERS))
        .chain(std::iter::once(&BEATS))
}

/// BirdNET V2.4's and BattyBirdNET's files (they share the backbone),
/// without Perch's or BirdNET+ V3.0's.
pub fn birdnet_files() -> impl Iterator<Item = &'static ModelFile> {
    [&BACKBONE, &BIRDNET_LABELS]
        .into_iter()
        .chain(BAT_HEADS.iter())
        .chain(BAT_LABELS.iter())
}

/// The catalog entry stored under `id`, if any. The Tauri commands accept only
/// these names.
pub fn file_by_id(id: &str) -> Option<&'static ModelFile> {
    all_files().find(|f| f.id == id)
}

/// The retired file stored under `id`, if any. The Tauri command that deletes
/// a file accepts these names too.
pub fn retired_file_by_id(id: &str) -> Option<&'static ModelFile> {
    RETIRED_FILES.into_iter().find(|f| f.id == id)
}

/// Licence and credit for a method, to show with its results and in About.
#[derive(Clone, Copy, Debug)]
pub struct Attribution {
    /// The model's name, e.g. "BirdNET V2.4".
    pub name: &'static str,
    /// Line required wherever the results appear.
    pub powered_by: &'static str,
    pub powered_by_url: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    /// Who made the model and the files, one line each.
    pub credits: &'static [&'static str],
    /// The paper to cite.
    pub citation: &'static str,
    /// Where the files come from, and the revision they are pinned to.
    pub source_url: &'static str,
    pub revision: &'static str,
}

/// The location list ("unlikely here") for BirdNET's and Perch's results.
const GEOMODEL_CREDIT: &str = "\"Unlikely here\" uses the BirdNET+ Geomodel v3.0.4 by the BirdNET team (github.com/birdnet-team/geomodel, Apache 2.0), converted to ONNX by tphakala.";

const BIRDNET_CREDITS: &[&str] = &[
    "BirdNET was developed by the K. Lisa Yang Center for Conservation Bioacoustics at the Cornell Lab of Ornithology and Chemnitz University of Technology.",
    "ONNX conversion by tphakala (huggingface.co/tphakala).",
    GEOMODEL_CREDIT,
];

const BATTY_CREDITS: &[&str] = &[
    "BirdNET was developed by the K. Lisa Yang Center for Conservation Bioacoustics at the Cornell Lab of Ornithology and Chemnitz University of Technology.",
    "BattyBirdNET bat classifiers by rdz-oss (Zinck 2023), github.com/rdz-oss/BattyBirdNET-Analyzer.",
    "ONNX conversion by tphakala (huggingface.co/tphakala).",
];

const CITATION: &str = "Kahl, S., Wood, C. M., Eibl, M., & Klinck, H. (2021). BirdNET: A deep learning solution for avian diversity monitoring. Ecological Informatics, 61, 101236.";

const PERCH_CREDITS: &[&str] = &[
    "Perch 2.0 was developed by Google DeepMind.",
    "Split into two smaller files for this app by Oversample (huggingface.co/pengowray/perch-v2-tract).",
    "English names from Xeno-Canto's species lists, the Oversample names list (IUCN Red List, Catalogue of Life, Wikidata and others) and the BirdNET+ Geomodel's labels.",
    GEOMODEL_CREDIT,
];

const PERCH_CITATION: &str =
    "Perch 2.0: The Bittern Lesson for Bioacoustics (2025). arXiv:2508.04665.";

const BIRDNET_V3_CREDITS: &[&str] = &[
    "BirdNET+ V3.0 was developed by the BirdNET team.",
    "Oversample downloads a copy of the team's pruned float16 model file, version 3.0.1, unchanged from the one on Zenodo (zenodo.org/records/24362980), and converts it to float32 on this device.",
    "The model's acceptable use policy is published in the same Zenodo record.",
    GEOMODEL_CREDIT,
];

const BIRDNET_V3_CITATION: &str = "Lasseck, M., Eibl, M., Klinck, H., & Kahl, S. (2026). BirdNET+ V3.0 model files (Version 3.0.1). Zenodo. doi:10.5281/zenodo.24362980.";

/// Licence and credit for the bird boxes (BirdBox's Just-Bird), shown with
/// BirdNET+ V3.0's when boxes are on. Credits from BirdBox's `CITATION.cff`.
pub const JUST_BIRD_ATTRIBUTION: Attribution = Attribution {
    name: "BirdBox Just-Bird",
    powered_by: "Bird boxes by BirdBox",
    powered_by_url: "https://github.com/birdnet-team/BirdBox",
    licence: "AGPL-3.0",
    licence_url: "https://www.gnu.org/licenses/agpl-3.0.html",
    credits: &[
        "Bird boxes: BirdBox Just-Bird model, version 2.1.0, by Elias Schlosser, Stefan Kahl and Maximilian Eibl (BirdNET Team). Model weights licensed under the GNU AGPL-3.0; trained with Ultralytics YOLO11 (Jocher and Qiu, 2024). Source: github.com/birdnet-team/BirdBox.",
        "Oversample downloads the model file of BirdBox's browser demo, version 2.1.0, unchanged from GitHub, and takes the network out of it and converts it to float32 on this device.",
    ],
    citation: "Schlosser, E., Kahl, S., & Eibl, M. BirdBox (Version 2.1.0). github.com/birdnet-team/BirdBox.",
    source_url: "https://github.com/birdnet-team/BirdBox/tree/v2.1.0",
    revision: "v2.1.0",
};

/// The Zenodo record version BirdNET+ V3.0 comes from.
pub const BIRDNET_V3_REVISION: &str = "3.0.1";

pub fn attribution(method: Method) -> Attribution {
    match method {
        Method::BirdNet => Attribution {
            name: "BirdNET V2.4",
            powered_by: "Powered by BirdNET",
            powered_by_url: "https://birdnet.cornell.edu/",
            licence: "CC BY-NC-SA 4.0",
            licence_url: "https://creativecommons.org/licenses/by-nc-sa/4.0/",
            credits: BIRDNET_CREDITS,
            citation: CITATION,
            source_url: "https://huggingface.co/tphakala/BattyBirdNET-onnx",
            revision: BATTY_REV,
        },
        Method::Bats => Attribution {
            name: "BattyBirdNET",
            powered_by: "Powered by BirdNET",
            powered_by_url: "https://birdnet.cornell.edu/",
            licence: "CC BY-NC-SA 4.0",
            licence_url: "https://creativecommons.org/licenses/by-nc-sa/4.0/",
            credits: BATTY_CREDITS,
            citation: CITATION,
            source_url: "https://huggingface.co/tphakala/BattyBirdNET-onnx",
            revision: BATTY_REV,
        },
        Method::Perch => Attribution {
            name: "Perch 2.0",
            powered_by: "Perch 2.0 by Google DeepMind",
            powered_by_url: "https://www.kaggle.com/models/google/bird-vocalization-classifier",
            licence: "Apache 2.0",
            licence_url: "https://www.apache.org/licenses/LICENSE-2.0",
            credits: PERCH_CREDITS,
            citation: PERCH_CITATION,
            source_url: "https://huggingface.co/pengowray/perch-v2-tract",
            revision: PERCH_REVISION,
        },
        Method::BirdNetV3 => Attribution {
            name: "BirdNET+ V3.0",
            powered_by: "Powered by BirdNET+ V3.0",
            powered_by_url: "https://birdnet.cornell.edu/",
            licence: "Apache 2.0",
            licence_url: "https://www.apache.org/licenses/LICENSE-2.0",
            credits: BIRDNET_V3_CREDITS,
            citation: BIRDNET_V3_CITATION,
            source_url: "https://zenodo.org/records/24362980",
            revision: BIRDNET_V3_REVISION,
        },
    }
}

/// The revision of the BirdNET label list (a different repository from the
/// model files).
pub const BIRDNET_LABELS_REVISION: &str = BIRDNET_REV;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_safe() {
        let ids: Vec<&str> = all_files().chain(RETIRED_FILES).map(|f| f.id).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        for id in ids {
            assert!(id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')));
        }
    }

    #[test]
    fn retired_files_are_not_in_the_catalog() {
        for f in RETIRED_FILES {
            assert!(file_by_id(f.id).is_none(), "{}", f.id);
            assert_eq!(retired_file_by_id(f.id), Some(f));
        }
        assert!(retired_file_by_id(DENOISER.id).is_none());
        assert!(DENOISER.url.ends_with(DENOISER.id));
    }

    #[test]
    fn region_files_line_up() {
        for r in BatRegion::ALL {
            assert_eq!(bat_head(r).kind, FileKind::BatHead(r));
            assert_eq!(bat_labels(r).kind, FileKind::BatLabels(r));
            assert!(bat_head(r).id.contains(r.file_stem()));
            assert!(bat_head(r).url.ends_with(bat_head(r).id));
        }
        assert_eq!(
            bat_head(BatRegion::BavariaHigh).id,
            "BattyBirdNET-Bavaria-256kHz-high_fp32.onnx"
        );
        assert_eq!(
            bat_labels(BatRegion::UsaEast).url,
            "https://huggingface.co/tphakala/BattyBirdNET-onnx/resolve/f685d7f7de1805ef83f71ffaad7440a8f40b4e10/labels/BattyBirdNET-USA-EAST-256kHz_Labels.txt"
        );
    }

    #[test]
    fn all_regions_needs_every_head_and_label_list() {
        let files = ModelChoice::Bats(BatScope::All).files();
        assert_eq!(files.len(), 1 + 2 * BatRegion::ALL.len());
        assert_eq!(files[0], &BACKBONE);
        for r in BatRegion::ALL {
            assert!(files.contains(&bat_head(r)) && files.contains(&bat_labels(r)));
        }
        let one = ModelChoice::Bats(BatScope::Region(BatRegion::Uk)).files();
        assert_eq!(
            one,
            vec![
                &BACKBONE,
                bat_head(BatRegion::Uk),
                bat_labels(BatRegion::Uk)
            ]
        );
        assert!(file_by_id(ALL_BAT_HEADS_KEY).is_none());
    }

    #[test]
    fn perch_files_are_pinned() {
        for f in PERCH_FILES {
            assert!(file_by_id(f.id).is_some());
            assert_eq!(f.sha256.len(), 64);
        }
        for f in [&PERCH_EMBEDDING, &PERCH_CLASSIFIER] {
            assert!(f.url.contains(PERCH_REVISION));
            assert!(f.url.ends_with(f.id));
        }
        assert!(PERCH_LABELS.url.contains(PERCH_LABELS_REVISION));
    }

    #[test]
    fn just_bird_is_pinned_and_not_part_of_a_v3_run() {
        assert_eq!(file_by_id(JUST_BIRD.id), Some(&JUST_BIRD));
        assert_eq!(JUST_BIRD.part(), Some(ModelPart::JustBird));
        assert!(JUST_BIRD.url.contains("/v2.1.0/"));
        assert_eq!(JUST_BIRD.sha256.len(), 64);
        assert!(!ModelChoice::BirdNetV3.files().contains(&&JUST_BIRD));
    }

    #[test]
    fn source_layers_is_a_catalog_file_outside_the_worker() {
        assert_eq!(file_by_id(SOURCE_LAYERS.id), Some(&SOURCE_LAYERS));
        assert!(retired_file_by_id(SOURCE_LAYERS.id).is_none());
        assert_eq!(SOURCE_LAYERS.part(), None);
        assert_eq!(SOURCE_LAYERS.sha256.len(), 64);
        assert!(SOURCE_LAYERS.url.ends_with(SOURCE_LAYERS.id));
        assert!(!ModelChoice::BirdNetV3.files().contains(&&SOURCE_LAYERS));
        assert!(!birdnet_files().any(|f| f.id == SOURCE_LAYERS.id));
    }

    #[test]
    fn an_uploaded_beat_model_has_a_fixed_address() {
        assert_eq!(file_by_id(BEATS.id), Some(&BEATS));
        assert_eq!(BEATS.sha256.len(), 64);
        assert!(BEATS.url.ends_with(BEATS.id));
        assert_eq!(BEATS_UPLOADED, !BEATS.url.contains("/resolve/main/"));
    }

    #[test]
    fn birdnet_v3_is_one_pinned_file() {
        assert_eq!(file_by_id(BIRDNET_V3.id), Some(&BIRDNET_V3));
        assert_eq!(BIRDNET_V3.sha256.len(), 64);
        assert_eq!(ModelChoice::BirdNetV3.files(), vec![&BIRDNET_V3]);
        assert_eq!(BIRDNET_V3.part(), Some(ModelPart::BirdNetV3));
        assert!(!birdnet_files().any(|f| f.id == BIRDNET_V3.id));
    }
}
