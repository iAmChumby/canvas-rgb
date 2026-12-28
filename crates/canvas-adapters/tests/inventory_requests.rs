//! Failing tests for Task 10 (#1162): unsupported HID device inventory and privacy rules.

use canvas_adapters::inventory::{
    classify_device, unknown_devices_with, CandidateClass, HidBus, HidListing, HidSeen,
};
use canvas_proto::device::{DeviceBus, HidInterface};

struct FakeListing(Vec<HidSeen>);

impl HidListing for FakeListing {
    fn list(&self) -> Result<Vec<HidSeen>, String> {
        Ok(self.0.clone())
    }
}

fn seen(
    vid: u16,
    pid: u16,
    release: u16,
    iface: (i32, u16, u16),
    product: &str,
    bus: DeviceBus,
) -> HidSeen {
    HidSeen {
        vid,
        pid,
        release,
        interface: iface.0,
        usage_page: iface.1,
        usage: iface.2,
        product: product.into(),
        bus,
    }
}

#[test]
fn supported_and_openrgb_devices_are_left_out() {
    let listing = FakeListing(vec![
        seen(0x3151, 0x4015, 0x0100, (2, 0xFFFF, 0x0002), "MonsGeek Keyboard", DeviceBus::Usb),
        seen(0x0B05, 0x19AF, 0x0100, (0, 0xFF72, 0x00A1), "ASUS Aura LED Controller", DeviceBus::Usb),
        seen(0x1234, 0x5678, 0x0200, (0, 0x0001, 0x0006), "Unknown RGB Keyboard", DeviceBus::Usb),
    ]);
    let supported = vec![(0x3151, 0x4015)];
    let openrgb = vec![r"openrgb:HID: \\?\HID#VID_0B05&PID_19AF&MI_00#9&1234".to_string()];

    let got = unknown_devices_with(&listing.list().unwrap(), &supported, &openrgb, &|s| s.to_string());
    assert_eq!(got.devices.len(), 1);
    assert_eq!(got.devices[0].vid, 0x1234);
    assert_eq!(got.devices[0].pid, 0x5678);
    assert!(got.other.is_empty());
}

#[test]
fn several_interfaces_of_one_device_are_one_entry() {
    let listed = vec![
        seen(0x1234, 0xABCD, 0x0101, (0, 0x0001, 0x0006), "Glow Board", DeviceBus::Usb),
        seen(0x1234, 0xABCD, 0x0101, (1, 0x000C, 0x0001), "Glow Board", DeviceBus::Usb),
        seen(0x1234, 0xABCD, 0x0101, (2, 0xFF00, 0x0001), "", DeviceBus::Usb),
    ];

    let got = unknown_devices_with(&listed, &[], &[], &|s| s.to_string());
    assert_eq!(got.devices.len(), 1);
    assert_eq!(got.devices[0].product, "Glow Board");
    assert_eq!(got.devices[0].interfaces.len(), 3);
    assert_eq!(got.devices[0].interfaces[0], HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0006 });
    assert_eq!(got.devices[0].interfaces[2], HidInterface { interface: 2, usage_page: 0xFF00, usage: 0x0001 });
}

#[test]
fn noise_devices_are_excluded_and_uncertain_ones_go_to_other() {
    // RGB candidates
    assert_eq!(
        classify_device("Keychron Q1", &[HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0006 }], HidBus::Usb),
        CandidateClass::RgbCandidate,
    );
    assert_eq!(
        classify_device("Gaming Mouse", &[HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0002 }], HidBus::Usb),
        CandidateClass::RgbCandidate,
    );
    assert_eq!(
        classify_device("Pro Controller", &[HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0005 }], HidBus::Bluetooth),
        CandidateClass::RgbCandidate,
    );
    assert_eq!(
        classify_device("Cloud Headset", &[HidInterface { interface: 0, usage_page: 0x000C, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::RgbCandidate,
    );
    assert_eq!(
        classify_device("Desk Light Strip", &[HidInterface { interface: 0, usage_page: 0x0059, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::RgbCandidate,
    );
    assert_eq!(
        classify_device("RGB Fan Hub", &[HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::RgbCandidate,
    );

    // Excluded noise
    assert_eq!(
        classify_device("HD Pro Webcam", &[HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::Excluded,
    );
    assert_eq!(
        classify_device("Intel(R) Wireless Bluetooth Radio", &[HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::Excluded,
    );
    assert_eq!(
        classify_device("Touch Screen", &[HidInterface { interface: 0, usage_page: 0x000D, usage: 0x0004 }], HidBus::Usb),
        CandidateClass::Excluded,
    );
    assert_eq!(
        classify_device("APC Back-UPS", &[HidInterface { interface: 0, usage_page: 0x0084, usage: 0x0004 }, HidInterface { interface: 1, usage_page: 0xFF00, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::Excluded,
    );
    assert_eq!(
        classify_device("HID-compliant system controller", &[HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0080 }], HidBus::Usb),
        CandidateClass::Excluded,
    );
    assert_eq!(
        classify_device("Virtual HID Device", &[HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::Excluded,
    );

    // Doubt -> Other devices
    assert_eq!(
        classify_device("USB Dial", &[HidInterface { interface: 0, usage_page: 0x000C, usage: 0x0001 }], HidBus::Usb),
        CandidateClass::Other,
    );
}

#[test]
fn product_name_goes_through_scrubber_and_has_no_serial_path_or_container_id() {
    let listed = vec![seen(
        0x1234,
        0x5678,
        0x0100,
        (0, 0x0001, 0x0006),
        "Alice Keyboard",
        DeviceBus::Usb,
    )];
    let got = unknown_devices_with(&listed, &[], &[], &|s| s.replace("Alice", "<user>"));
    let json = serde_json::to_string(&got).unwrap();
    assert!(!json.contains("Alice"), "{json}");
    assert!(json.contains("<user> Keyboard"), "{json}");
    assert!(!json.contains("serial"), "{json}");
    assert!(!json.contains("path"), "{json}");
    assert!(!json.contains("container"), "{json}");
}

#[test]
fn a_hostile_name_is_cleaned_before_it_is_scrubbed() {
    let name = "Al\u{200B}ice\u{1b}]0;x\u{7} Key\u{202E}board\n9. Fake";
    let listed = vec![seen(0x1234, 0x5678, 0x0100, (0, 0x0001, 0x0006), name, DeviceBus::Unknown)];
    let got = unknown_devices_with(&listed, &[], &[], &|s| s.replace("Alice", "<user>"));
    let entry = got.devices.iter().chain(&got.other).next().expect("listed");
    assert_eq!(entry.product, "<user> ]0;x Keyboard 9. Fake");
    assert_eq!(entry.bus, DeviceBus::Unknown);
}

#[test]
fn inventory_source_never_opens_writes_or_reads_serials_or_paths() {
    let source = include_str!("../src/inventory.rs");
    let prod = source.split("#[cfg(test)]").next().unwrap();
    // Strip comments so prose explaining what we do NOT call doesn't trip the scan.
    let code: String = prod
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    for forbidden in [
        "send_feature_report",
        "send_output_report",
        "get_feature_report",
        ".write(",
        ".open(",
        ".open_path(",
        "serial_number",
        ".path(",
        "container_id",
    ] {
        assert!(!code.contains(forbidden), "inventory.rs must not call/use `{forbidden}`");
    }
}
