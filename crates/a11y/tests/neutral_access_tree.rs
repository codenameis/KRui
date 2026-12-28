use krui_a11y::{
    A11yAction, A11yNodeDescriptor, AccessibilityEngine, Focusability, LabelOrigin, SemanticRole,
};
use krui_style::LayoutRect;

fn descriptor(
    id: u64,
    role: SemanticRole,
    label: Option<&str>,
    value: Option<&str>,
    is_secret: bool,
    children: Vec<u64>,
) -> A11yNodeDescriptor {
    A11yNodeDescriptor {
        id,
        role,
        label: label.map(str::to_string),
        value: value.map(str::to_string),
        url: None,
        label_origin: LabelOrigin::Fallback,
        is_secret,
        is_disabled: false,
        focusability: if role.is_focusable() {
            Focusability::Focusable
        } else {
            Focusability::NotFocusable
        },
        is_checked: None,
        bounds: LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 32.0,
        },
        children,
    }
}

#[test]
fn neutral_access_tree_masks_secrets_sanitizes_bounds_and_tracks_focus() {
    let mut engine = AccessibilityEngine::new();
    let descs = vec![
        descriptor(
            1,
            SemanticRole::Window,
            Some("App"),
            None,
            false,
            vec![2, 3, 999],
        ),
        A11yNodeDescriptor {
            url: Some("https://secret.example".to_string()),
            bounds: LayoutRect {
                x: f32::NAN,
                y: f32::INFINITY,
                width: -4.0,
                height: f32::NEG_INFINITY,
            },
            ..descriptor(
                2,
                SemanticRole::PasswordInput,
                Some("pw-leak"),
                Some("hunter2"),
                true,
                vec![],
            )
        },
        descriptor(3, SemanticRole::ComboBox, Some("Pick"), None, false, vec![]),
    ];

    engine.set_focus(Some(3));
    let tree = engine.build_access_tree(&descs, 1);
    assert_eq!(tree.root_id, 1);
    assert_eq!(tree.focus_id, 3);
    assert_eq!(tree.nodes[0].children, vec![2, 3]);

    let pwd = &tree.nodes[1];
    assert_eq!(pwd.label.as_deref(), Some("Password input"));
    assert_eq!(
        pwd.value.as_deref(),
        Some(AccessibilityEngine::MASKED_SECRET_PLACEHOLDER)
    );
    assert!(pwd.url.is_none());
    assert_eq!(
        pwd.bounds,
        LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }
    );
    assert!(pwd.supports_action(A11yAction::Focus));
    assert!(pwd.supports_action(A11yAction::SetValue));

    let combo = &tree.nodes[2];
    assert!(combo.supports_action(A11yAction::Focus));
    assert!(combo.supports_action(A11yAction::Click));
    assert!(!combo.supports_action(A11yAction::SetValue));
}

#[cfg(feature = "accesskit")]
#[test]
fn neutral_action_request_converts_from_accesskit() {
    use krui_a11y::{A11yActionData, A11yActionRequest, accesskit};

    let set_val = accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(42),
        data: Some(accesskit::ActionData::Value("hello".into())),
    };
    let converted = A11yActionRequest::try_from(&set_val).expect("supported action");
    assert_eq!(converted.action, A11yAction::SetValue);
    assert_eq!(converted.target, 42);
    assert_eq!(converted.data, Some(A11yActionData::Value("hello".into())));

    let num_val = accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(7),
        data: Some(accesskit::ActionData::NumericValue(12.5)),
    };
    assert_eq!(
        A11yActionRequest::from_accesskit(&num_val).and_then(|r| r.data),
        Some(A11yActionData::NumericValue(12.5))
    );

    let unsupported = accesskit::ActionRequest {
        action: accesskit::Action::Blur,
        target: accesskit::NodeId(7),
        data: None,
    };
    assert!(A11yActionRequest::from_accesskit(&unsupported).is_none());
}
