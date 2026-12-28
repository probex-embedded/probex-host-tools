// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[test]
fn review_requires_at_least_one_nonblank_field() {
    let mut inspector = Inspector::default();
    inspector.fields.insert("MODE".into(), " \t".into());
    inspector.fields.insert("ENABLE".into(), "0".into());
    assert!(inspector.has_field_edits());
    inspector.fields.get_mut("ENABLE").unwrap().clear();
    assert!(!inspector.has_field_edits());
}

#[test]
fn only_successful_readback_retires_the_submitted_fields() {
    let path = "GPIO.STATUS".to_string();
    let mut panel = Inspector {
        register: path.clone(),
        ..Default::default()
    };
    panel.fields.insert("FLAG".into(), "1".into());
    panel.fields.insert("MODE".into(), "2".into());
    let edits = panel.pending_edits().unwrap();
    panel.apply(Readout::Registers(vec![(path.clone(), 0)]));
    assert_eq!(panel.pending_edits().unwrap(), edits);
    panel.fields.insert("MODE".into(), "3".into());
    panel.apply(Readout::WrittenFields {
        path: path.clone(),
        value: 2,
        edits,
    });
    assert_eq!(panel.pending_edits().unwrap(), [("MODE".into(), 3)]);
    assert_eq!(panel.values[&path], 2);
    panel.apply(Readout::WrittenFields {
        path: "OTHER.REG".into(),
        value: 0,
        edits: vec![("MODE".into(), 3)],
    });
    assert!(panel.has_field_edits());
}

#[test]
fn successive_writes_do_not_repeat_clear_or_toggle_commands() {
    for (rule, command, neutral) in [
        ("oneToClear", 1, 0),
        ("zeroToClear", 0, 0x80),
        ("oneToToggle", 1, 0),
    ] {
        let xml = super::super::inspector_backend::tests::SVD.replace("oneToClear", rule);
        let device = SvdDevice::parse(&xml).unwrap();
        let path = "GPIO.STATUS".to_string();
        let reg = device.resolve_register(&path).unwrap();
        let mut panel = Inspector {
            register: path.clone(),
            ..Default::default()
        };
        panel.fields.insert("FLAG".into(), command.to_string());
        let edits = panel.pending_edits().unwrap();
        assert_eq!(
            field_write(&device, &reg, 0x80, &edits).unwrap(),
            command << 7
        );
        panel.apply(Readout::WrittenFields {
            path,
            value: 0,
            edits,
        });
        assert!(!panel.has_field_edits());
        panel.fields.insert("MODE".into(), "2".into());
        assert_eq!(
            field_write(&device, &reg, 0, &panel.pending_edits().unwrap()).unwrap(),
            neutral | 2,
            "{rule}"
        );
    }
}

#[test]
fn detach_failure_reports_error_without_repeating_confirmed_fields() {
    let mut panel = Inspector {
        register: "GPIO.STATUS".into(),
        ..Default::default()
    };
    panel.fields.insert("FLAG".into(), "1".into());
    panel.data = vec![1, 2];
    panel.previous = vec![3, 4];
    panel
        .apply_completed(false, Err("stale".into()))
        .unwrap_err();
    assert_eq!(panel.data, [1, 2]);
    let readout = || Readout::WrittenFields {
        path: "GPIO.STATUS".into(),
        value: 0,
        edits: vec![("FLAG".into(), 1)],
    };
    assert!(panel
        .apply_completed(true, Err("readback failed".into()))
        .is_err());
    panel
        .apply_completed(false, Ok((readout(), Ok(()))))
        .unwrap();
    assert!(panel.has_field_edits());
    assert!(panel.data.is_empty() && panel.previous.is_empty());
    assert!(panel.values.is_empty());
    let result = panel.apply_completed(true, Ok((readout(), Err("detach failed".into()))));
    assert_eq!(result.unwrap_err(), "detach failed");
    assert!(!panel.has_field_edits());
    assert_eq!(panel.values["GPIO.STATUS"], 0);
}
