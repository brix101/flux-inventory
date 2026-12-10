use laravel::model::model;
use laravel::time::Timestamp;

/// A company's own numbering for one document type (Settings → Company's Document numbers): the
/// prefix pattern and digits, such as `PO/{yy}/` with 4 digits. A row exists only once edited;
/// without one the type uses its default from `numbering::DOCUMENT_TYPES`. Not audited: a save
/// writes its lines on the company's history (`numbering::save_document_numbers`).
#[model]
pub struct DocumentNumberFormat {
    pub id: i64,
    pub company_id: i64,
    /// The document type's code, such as `PO`.
    pub code: String,
    /// The prefix pattern, under the same rules as a SKU prefix (`numbering::check_prefix_pattern`).
    pub prefix: String,
    /// How many digits the number is padded to (1 to 10).
    pub padding: i16,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
