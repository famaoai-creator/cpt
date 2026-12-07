use serde::{Deserialize, Serialize};

/// Structured metadata for one document read. The canonical Markdown itself
/// stays in the perception result's `text`; this object is additive structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentRead {
    pub schema: String,
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<DocumentSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<DocumentTable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<DocumentImage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Text recognized from rendered pages or embedded images when OCR was requested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ocr: Vec<DocumentOcr>,
    #[serde(default)]
    pub truncated: bool,
}

impl DocumentRead {
    pub fn new(format: impl Into<String>) -> Self {
        Self {
            schema: "cpt.document-read/1".into(),
            format: format.into(),
            title: None,
            sections: Vec::new(),
            tables: Vec::new(),
            images: Vec::new(),
            warnings: Vec::new(),
            ocr: Vec::new(),
            truncated: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSection {
    pub kind: String,
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub has_notes: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentTable {
    pub name: String,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentImage {
    pub location: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default)]
    pub decorative: bool,
}

/// Text recognized by OCR for one page or embedded image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentOcr {
    pub location: String,
    pub source: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadOutput {
    pub markdown: String,
    pub document: DocumentRead,
}
