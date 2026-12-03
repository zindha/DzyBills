use dzybills_domain::{SyncEvent, SyncScope, SyncStatus};

pub fn scope() -> SyncScope {
    SyncScope {
        tenant_id: "tenant-a".into(),
        branch_id: "branch-a".into(),
        terminal_id: "terminal-a".into(),
    }
}

pub fn invoice() -> SyncEvent {
    SyncEvent {
        event_id: "event-1".into(),
        tenant_id: "tenant-a".into(),
        branch_id: "branch-a".into(),
        terminal_id: Some("terminal-a".into()),
        entity_type: "invoice".into(),
        entity_id: "invoice-1".into(),
        operation: "create".into(),
        payload_json: serde_json::json!({
            "invoice_number": "A/2026-27/0001", "payment_mode": "upi",
            "taxable_paise": 53571, "cgst_paise": 3214, "sgst_paise": 3215,
            "round_off_paise": 0, "total_paise": 60000, "created_at": 100,
            "lines": [{
                "medicine_id": "med-1", "batch_id": "batch-1", "medicine_name": "Paracetamol",
                "hsn_code": "30049099", "batch_number": "B1", "expiry": "2999-12-31",
                "units": 3, "unit_price_paise": 20000, "gst_rate_percent": 12,
                "taxable_paise": 53571, "cgst_paise": 3214, "sgst_paise": 3215,
                "total_paise": 60000, "cost_per_unit_paise": 12500
            }]
        })
        .to_string(),
        status: SyncStatus::Pending,
        attempts: 0,
        last_error: None,
        created_at: 100,
        sent_at: None,
        applied_at: None,
    }
}
