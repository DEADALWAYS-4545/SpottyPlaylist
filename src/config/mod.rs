pub mod secrets;
pub mod templates;

pub use secrets::{is_dpapi_encoded, DpapiProtector, PlaintextProtector, SecretProtector, DPAPI_PREFIX};
pub use templates::{defaults as template_defaults, render_template, ReplyTemplates, TemplateContext};
