//! Conversion to the public Act response, independent of engine execution.
use super::{PathBuf, Serialize, Used};

/// What one perception call did.
#[derive(Debug, Clone, Serialize)]
pub struct Perceived {
    pub engine: String,
    /// The engine ships with cpt and ran on this machine.
    pub builtin: bool,
    /// Text for read and listen; the audio file for speak.
    pub text: String,
    /// Structured document metadata when the document engine read the input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<cpt_document::DocumentRead>,
    /// The extension-owned structured form of the result. For a document this is the
    /// same value as the compatibility `document` field, unless it exceeds the payload cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
    /// Why the payload is absent even though a structured result exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_omitted: Option<PayloadOmitted>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out: Option<PathBuf>,
    /// Embedded images extracted by `cpt read --images`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted_images: Vec<WrittenImage>,
    /// The tool runtimes that ran: which program, its hash.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Used>,
}

/// Largest serialized extension payload in one `cpt.act/1` result. A larger document
/// keeps the compatibility `document` field but does not duplicate it into `payload`.
pub(super) const MAX_ACT_PAYLOAD_BYTES: usize = cpt_adapter::driver::PAYLOAD_BYTES_MAX;

/// Why an extension payload is not in the result. This is core-owned envelope metadata:
/// it says that omission happened and gives the size facts, without interpreting the payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PayloadOmitted {
    pub schema: String,
    pub reason: String,
    pub bytes: usize,
    pub limit: usize,
}

impl Perceived {
    /// Set the document's compatibility field and its payload together: the read,
    /// URL-read and OCR paths cannot drift apart. The cap is measured after serializing
    /// the payload as compact UTF-8 JSON; exactly the cap still goes out.
    pub(super) fn set_document(&mut self, document: cpt_document::DocumentRead) {
        self.payload = None;
        self.payload_omitted = None;
        let bytes = serde_json::to_vec(&document).expect("DocumentRead serializes");
        if bytes.len() <= MAX_ACT_PAYLOAD_BYTES {
            self.payload = Some(serde_json::from_slice(&bytes).expect("DocumentRead payload round-trips"));
        } else {
            self.payload_omitted = Some(PayloadOmitted {
                schema: document.schema.clone(),
                reason: "payload exceeds the compact serialized UTF-8 size limit".into(),
                bytes: bytes.len(),
                limit: MAX_ACT_PAYLOAD_BYTES,
            });
        }
        self.document = Some(document);
    }
}

/// One embedded image written by `cpt read --images`.
#[derive(Debug, Clone, Serialize)]
pub struct WrittenImage {
    pub path: PathBuf,
    pub location: String,
    pub source: String,
    pub format: String,
    pub sha256: String,
    pub bytes: usize,
}
