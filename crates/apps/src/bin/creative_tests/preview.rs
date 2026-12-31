use apps::creative::{DocSession, load_project_doc, save_project_doc};
use apps::mcp_image::{CropRegion, MCP_IMAGE_KEY};
use base64::{Engine, engine::general_purpose::STANDARD};
use creative::{Actor, AssetKind, StudioProject};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[allow(dead_code)] // Ondel shares the document checks but offers no batch command.
pub fn check_batch<T: Clone + PartialEq + std::fmt::Debug>(
    original: &T,
    step: Value,
    apply: impl Fn(&[Value]) -> Result<T, String>,
) -> T {
    let before = original.clone();
    assert!(apply(&[]).is_err());
    assert!(apply(&vec![step.clone(); 257]).is_err());
    let err = apply(&[step.clone(), json!({"op":"unknown-operation"})]).unwrap_err();
    assert!(err.contains("step #1"), "{err}");
    assert_eq!(original, &before);
    let candidate = apply(&[step]).unwrap();
    assert_ne!(original, &candidate);
    candidate
}

pub fn check_document<T>(
    empty: T,
    populated: T,
    kind: AssetKind,
    render: impl Fn(&T, Option<CropRegion>) -> Result<Value, String>,
) where T: Clone + PartialEq + std::fmt::Debug + Serialize + DeserializeOwned {
    for doc in [&empty, &populated] {
        let before = doc.clone();
        for region in [None, Some(CropRegion { x: 0., y: 0., width: 32., height: 32. })] {
            let reply = render(doc, region).unwrap();
            let bytes = STANDARD.decode(reply[MCP_IMAGE_KEY]["data"].as_str().unwrap()).unwrap();
            let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
            assert_eq!(reply["width"], image.width());
            assert_eq!(reply["height"], image.height());
            assert!(image.width().max(image.height()) <= 128);
        }
        assert!(render(doc, Some(CropRegion { x: -2., y: 0., width: 1., height: 1. })).is_err());
        assert_eq!(doc, &before);
    }
    let mut session = DocSession::new(empty.clone());
    session.history_mut().push("edit", Actor::Human, populated.clone());
    assert!(session.undo());
    assert_eq!(session.committed(), &empty);
    assert!(!session.can_undo());
    assert!(session.redo());
    assert_eq!(session.committed(), &populated);
    let dir = tempfile::tempdir().unwrap();
    let mut project = StudioProject::init(dir.path(), "Preview").unwrap();
    let path = "raw/document.json";
    save_project_doc(&mut project, "doc", "Document", kind, path, session.committed()).unwrap();
    let reopened = StudioProject::open(dir.path()).unwrap();
    assert_eq!(load_project_doc::<T>(&reopened, path).unwrap(), populated);
}
