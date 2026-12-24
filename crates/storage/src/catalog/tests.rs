use std::fmt::Write as _;
use std::io::{Cursor, Write};

use flate2::{Compression, write::GzEncoder};

use super::*;

const ROWS: &str = "A Para\t1250\tAcme Labs\tstrip of 10 tablets\tParacetamol 500 mg
Paraclear\t2300\tNorth Pharma\tbottle of 60 ml\tCetirizine 5 mg
Aspirin\t700\tSouth Works\tstrip of 5 tablets\tAcetylsalicylic acid
Paracetamol\t999\tAcme Labs\tstrip of 10 tablets\tParacetamol 500 mg\n";

async fn database() -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let database = Database::connect(directory.path().join("catalog.sqlite"))
        .await
        .unwrap();
    (directory, database)
}

fn gzip(text: &str) -> Cursor<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(text.as_bytes()).unwrap();
    Cursor::new(encoder.finish().unwrap())
}

async fn seed(database: &Database, rows: &str, version: i64) -> SeedReport {
    seed_catalog_from_reader(
        &database.pool,
        gzip(&format!("{HEADER}\n{rows}")),
        version,
        |_| {},
    )
    .await
    .unwrap()
}

fn names(rows: &[CatalogMedicine]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

#[tokio::test]
async fn connecting_migrates_the_catalogue_without_seeding_it() {
    let (_directory, database) = database().await;
    assert_eq!(
        database.catalog_status().await.unwrap(),
        CatalogStatus {
            total: 0,
            version: None,
            seeded: false,
        }
    );
}

#[tokio::test]
async fn seed_preserves_exact_fields_and_second_run_skips_without_decoding() {
    let (_directory, database) = database().await;
    let report = seed(&database, ROWS, 1).await;
    assert_eq!(
        report,
        SeedReport {
            inserted: 4,
            skipped: 0,
            version: 1
        }
    );
    let medicine = database
        .search_medicine_catalog("paracetamol", 1, None)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(medicine.name, "Paracetamol");
    assert_eq!(medicine.mrp_paise, 999);
    assert_eq!(medicine.manufacturer, "Acme Labs");
    assert_eq!(medicine.pack, "strip of 10 tablets");
    assert_eq!(medicine.composition, "Paracetamol 500 mg");
    assert_eq!(
        database
            .get_catalog_medicine(medicine.id, None)
            .await
            .unwrap(),
        Some(medicine)
    );

    let second = seed_catalog_from_reader(&database.pool, Cursor::new(b"invalid gzip"), 1, |_| {})
        .await
        .unwrap();
    assert_eq!(
        second,
        SeedReport {
            inserted: 0,
            skipped: 4,
            version: 1
        }
    );
    assert_eq!(
        database.catalog_status().await.unwrap(),
        CatalogStatus {
            total: 4,
            version: Some(1),
            seeded: true
        }
    );
    let duplicates: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM (SELECT name, pack FROM medicine_catalog GROUP BY name, pack HAVING COUNT(*) > 1)",
    ).fetch_one(&database.pool).await.unwrap();
    assert_eq!(duplicates, 0);
}

#[tokio::test]
async fn duplicate_source_rows_and_pack_variants_are_handled_without_overwrites() {
    let (_directory, database) = database().await;
    let rows = "Same\t100\tOriginal\tstrip\tIngredient
Same\t200\tChanged\tstrip\tChanged
Same\t300\tOriginal\tbottle\tIngredient\n";
    let report = seed(&database, rows, 1).await;
    assert_eq!(report.inserted, 2);
    assert_eq!(report.skipped, 1);
    let rows = database
        .search_medicine_catalog("same", 50, None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].mrp_paise, 100);
    assert_eq!(rows[1].mrp_paise, 300);
}

#[tokio::test]
async fn new_versions_add_missing_products_and_preserve_existing_edits() {
    let (_directory, database) = database().await;
    seed(&database, ROWS, 1).await;
    sqlx::query("UPDATE medicine_catalog SET mrp_paise = 4321, composition = 'Verified locally' WHERE name = 'Paracetamol'")
        .execute(&database.pool).await.unwrap();
    let report = seed(
        &database,
        &format!("{ROWS}New Brand\t2500\tNew Pharma\tbox\tNew ingredient\n"),
        2,
    )
    .await;
    assert_eq!(
        report,
        SeedReport {
            inserted: 1,
            skipped: 4,
            version: 2
        }
    );
    let old = database
        .search_medicine_catalog("paracetamol", 1, None)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(old.mrp_paise, 4321);
    assert_eq!(old.composition, "Verified locally");
    let status = database.catalog_status().await.unwrap();
    assert_eq!(
        status,
        CatalogStatus {
            total: 5,
            version: Some(2),
            seeded: true
        }
    );
    let older = seed_catalog_from_reader(&database.pool, Cursor::new(b"invalid gzip"), 1, |_| {})
        .await
        .unwrap();
    assert_eq!(older.version, 2);
    assert_eq!(database.catalog_status().await.unwrap(), status);
}

#[tokio::test]
async fn search_orders_prefix_before_contains_and_matches_composition_and_manufacturer() {
    let (_directory, database) = database().await;
    seed(&database, ROWS, 1).await;
    let rows = database
        .search_medicine_catalog("  PARA  ", 50, None)
        .await
        .unwrap();
    // The contains match sorts alphabetically first, but must rank after prefixes.
    assert_eq!(names(&rows), ["Paracetamol", "Paraclear", "A Para"]);
    let rows = database
        .search_medicine_catalog("cetirizine", 50, None)
        .await
        .unwrap();
    assert_eq!(names(&rows), ["Paraclear"]);
    let rows = database
        .search_medicine_catalog("ACME LABS", 50, None)
        .await
        .unwrap();
    assert_eq!(names(&rows), ["A Para", "Paracetamol"]);
    let rows = database
        .search_medicine_catalog("para", 1, None)
        .await
        .unwrap();
    assert_eq!(names(&rows), ["Paracetamol"]);
    assert!(
        database
            .search_medicine_catalog("   ", 50, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        database
            .search_medicine_catalog("", 50, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        database
            .search_medicine_catalog("para", 0, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        database
            .search_medicine_catalog("missing product", 50, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        database
            .get_catalog_medicine(-1, None)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn search_escapes_wildcard_and_escape_characters() {
    let (_directory, database) = database().await;
    seed(
        &database,
        "100% Cure\t100\tA_B Labs\tbox\tC\\D
1000 Cure\t100\tAXB Labs\tbox\tCCD\n",
        1,
    )
    .await;
    for query in ["%", "_", "\\"] {
        let rows = database
            .search_medicine_catalog(query, 50, None)
            .await
            .unwrap();
        assert_eq!(names(&rows), ["100% Cure"]);
    }
}

#[tokio::test]
async fn search_caps_even_an_unbounded_requested_limit() {
    let (_directory, database) = database().await;
    let mut rows = String::new();
    for index in 0..65 {
        writeln!(rows, "Product {index:02}\t100\tMaker\tbox\tIngredient").unwrap();
    }
    seed(&database, &rows, 1).await;
    let rows = database
        .search_medicine_catalog("product", u32::MAX, None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[0].name, "Product 00");
    assert_eq!(rows[49].name, "Product 49");
}

async fn actors(database: &Database) {
    sqlx::raw_sql(
        "INSERT INTO tenants VALUES ('tenant', 'Pharmacy', 'Owner', 0, 0);
         INSERT INTO branches (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
         VALUES ('branch', 'tenant', 'Main', 'MAIN', 'Chennai', 'Tamil Nadu', 'B1P1', 0, 0);
         INSERT INTO roles VALUES ('manager-role', 'tenant', 'MANAGER', 'Manager', 0);
         INSERT INTO roles VALUES ('pharmacist-role', 'tenant', 'PHARMACIST', 'Pharmacist', 0);
         INSERT INTO roles VALUES ('cashier-role', 'tenant', 'CASHIER', 'Cashier', 0);
         INSERT INTO users (id,tenant_id,branch_id,username,display_name,password_hash,is_active,created_at,updated_at) VALUES
             ('manager', 'tenant', 'branch', 'manager', 'Manager', 'unused', 1, 0, 0),
             ('pharmacist', 'tenant', 'branch', 'pharmacist', 'Pharmacist', 'unused', 1, 0, 0),
             ('cashier', 'tenant', 'branch', 'cashier', 'Cashier', 'unused', 1, 0, 0);
         INSERT INTO user_roles VALUES ('manager', 'manager-role', 0);
         INSERT INTO user_roles VALUES ('pharmacist', 'pharmacist-role', 0);
         INSERT INTO user_roles VALUES ('cashier', 'cashier-role', 0);",
    ).execute(&database.pool).await.unwrap();
}

#[tokio::test]
async fn search_and_lookup_enforce_the_existing_access_layer_before_reading_products() {
    let (_directory, database) = database().await;
    seed(&database, ROWS, 1).await;
    actors(&database).await;
    for actor in ["manager", "pharmacist"] {
        let rows = database
            .search_medicine_catalog("para", 1, Some(actor))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(
            get_catalog_medicine(&database.pool, rows[0].id, Some(actor))
                .await
                .unwrap()
                .is_some()
        );
    }
    for actor in ["cashier", "missing"] {
        for query in ["para", ""] {
            assert!(matches!(
                search_medicine_catalog(&database.pool, query, 50, Some(actor)).await,
                Err(StorageError::Forbidden)
            ));
        }
        assert!(matches!(
            database.get_catalog_medicine(1, Some(actor)).await,
            Err(StorageError::Forbidden)
        ));
    }
    sqlx::query("UPDATE users SET is_active = 0 WHERE id = 'manager'")
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(matches!(
        database
            .search_medicine_catalog("para", 50, Some("manager"))
            .await,
        Err(StorageError::Forbidden)
    ));
}

#[tokio::test]
async fn catalogue_seeding_does_not_change_tenant_medicines_or_unrelated_settings() {
    let (_directory, database) = database().await;
    actors(&database).await;
    sqlx::raw_sql(
        "INSERT INTO medicines (id, tenant_id, branch_id, name, dosage_form, schedule, hsn_code, gst_rate,
         units_per_strip, strips_per_box, reorder_level_units, created_at, updated_at)
         VALUES ('tenant-medicine', 'tenant', 'branch', 'Paracetamol', 'Tablet', 'h1', '30049099', 12, 10, 5, 20, 0, 0);
         INSERT INTO app_settings VALUES ('active_branch', 'branch');",
    ).execute(&database.pool).await.unwrap();
    let before: String = sqlx::query_scalar("SELECT json_object('id', id, 'name', name, 'schedule', schedule, 'hsn', hsn_code, 'gst', gst_rate, 'updated', updated_at) FROM medicines")
        .fetch_one(&database.pool).await.unwrap();
    seed(&database, ROWS, 1).await;
    seed(
        &database,
        "Paracetamol\t99999\tChanged\tstrip of 10 tablets\tChanged\n",
        2,
    )
    .await;
    let after: String = sqlx::query_scalar("SELECT json_object('id', id, 'name', name, 'schedule', schedule, 'hsn', hsn_code, 'gst', gst_rate, 'updated', updated_at) FROM medicines")
        .fetch_one(&database.pool).await.unwrap();
    assert_eq!(after, before);
    let active: String =
        sqlx::query_scalar("SELECT value FROM app_settings WHERE setting_key = 'active_branch'")
            .fetch_one(&database.pool)
            .await
            .unwrap();
    assert_eq!(active, "branch");
}

#[tokio::test]
async fn malformed_tsv_and_gzip_never_mark_a_version_complete() {
    for text in [
        "wrong header\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\nBrand\t10\tMaker\tpack\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\nBrand\t10\tMaker\tpack\tSalt\textra\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\nBrand\t-1\tMaker\tpack\tSalt\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\nBrand\t0\tMaker\tpack\tSalt\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\nBrand\tnan\tMaker\tpack\tSalt\n",
        "name\tmrp_paise\tmanufacturer\tpack\tcomposition\n \t10\tMaker\tpack\tSalt\n",
    ] {
        let (_directory, database) = database().await;
        assert!(matches!(
            seed_catalog_from_reader(&database.pool, gzip(text), 1, |_| {}).await,
            Err(StorageError::InvalidCatalog(_))
        ));
        assert_eq!(database.catalog_status().await.unwrap().version, None);
    }
    let (_directory, database) = database().await;
    assert!(matches!(
        seed_catalog_from_reader(&database.pool, Cursor::new(b"broken"), 1, |_| {}).await,
        Err(StorageError::CatalogRead(_))
    ));
    assert!(!database.catalog_status().await.unwrap().seeded);
}

#[tokio::test]
async fn committed_batches_survive_failure_and_retry_finishes_with_progress() {
    let (_directory, database) = database().await;
    let mut rows = String::new();
    for index in 0..1_002 {
        writeln!(rows, "Brand {index:04}\t100\tMaker\tbox\tIngredient").unwrap();
    }
    let broken = format!(
        "{HEADER}\n{}broken\n",
        rows.split_inclusive('\n').take(1_000).collect::<String>()
    );
    let mut progress = Vec::new();
    let result = seed_catalog_from_reader(&database.pool, gzip(&broken), 1, |report| {
        progress.push(report);
    })
    .await;
    assert!(matches!(result, Err(StorageError::InvalidCatalog(_))));
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].inserted, 1_000);
    assert_eq!(
        database.catalog_status().await.unwrap(),
        CatalogStatus {
            total: 1_000,
            version: None,
            seeded: false
        }
    );
    progress.clear();
    let report = seed_catalog_from_reader(
        &database.pool,
        gzip(&format!("{HEADER}\n{rows}")),
        1,
        |report| progress.push(report),
    )
    .await
    .unwrap();
    assert_eq!(
        report,
        SeedReport {
            inserted: 2,
            skipped: 1_000,
            version: 1
        }
    );
    assert_eq!(progress.last(), Some(&report));
    assert_eq!(database.catalog_status().await.unwrap().total, 1_002);
    assert!(database.catalog_status().await.unwrap().seeded);
}

#[tokio::test]
async fn invalid_completed_version_is_reported_without_mutation() {
    let (_directory, database) = database().await;
    sqlx::query("INSERT INTO app_settings VALUES ('medicine_catalog_version', 'invalid')")
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(matches!(
        database.catalog_status().await,
        Err(StorageError::InvalidCatalog(_))
    ));
    assert!(matches!(
        database.seed_medicine_catalog().await,
        Err(StorageError::InvalidCatalog(_))
    ));
}

#[tokio::test]
async fn public_seed_progress_fast_path_reports_the_durable_newer_version() {
    let (_directory, database) = database().await;
    seed(&database, ROWS, 2).await;
    let mut progress = Vec::new();
    let report = database
        .seed_medicine_catalog_with_progress(|report| progress.push(report))
        .await
        .unwrap();
    assert_eq!(
        report,
        SeedReport {
            inserted: 0,
            skipped: 4,
            version: 2
        }
    );
    assert_eq!(progress, [report]);
    assert_eq!(seed_medicine_catalog(&database.pool).await.unwrap(), report);
}

#[tokio::test]
async fn simultaneous_seeders_never_duplicate_products_or_downgrade_the_version() {
    let (directory, first) = database().await;
    let second = Database::connect(directory.path().join("catalog.sqlite"))
        .await
        .unwrap();
    let (older, newer) = tokio::join!(seed(&first, ROWS, 1), seed(&second, ROWS, 2));
    assert_eq!(older.inserted + newer.inserted, 4);
    assert_eq!(
        first.catalog_status().await.unwrap(),
        CatalogStatus {
            total: 4,
            version: Some(2),
            seeded: true
        }
    );
}

#[tokio::test]
async fn a_damaged_gzip_trailer_does_not_complete_an_upgrade() {
    let (_directory, database) = database().await;
    seed(&database, ROWS, 1).await;
    let mut damaged = gzip(&format!("{HEADER}\nNew Brand\t100\tMaker\tbox\tSalt\n")).into_inner();
    let checksum_index = damaged.len() - 8;
    damaged[checksum_index] ^= 0x80;
    assert!(matches!(
        seed_catalog_from_reader(&database.pool, Cursor::new(damaged), 2, |_| {}).await,
        Err(StorageError::CatalogRead(_))
    ));
    assert_eq!(database.catalog_status().await.unwrap().version, Some(1));
}

#[tokio::test]
async fn failed_database_batches_roll_back_and_leave_the_version_unset() {
    let (_directory, database) = database().await;
    sqlx::raw_sql(
        "CREATE TRIGGER reject_test_product BEFORE INSERT ON medicine_catalog
         WHEN NEW.name = 'Paraclear' BEGIN SELECT RAISE(ABORT, 'test rejection'); END;",
    )
    .execute(&database.pool)
    .await
    .unwrap();
    assert!(matches!(
        seed_catalog_from_reader(
            &database.pool,
            gzip(&format!("{HEADER}\n{ROWS}")),
            1,
            |_| {}
        )
        .await,
        Err(StorageError::Database(_))
    ));
    assert_eq!(
        database.catalog_status().await.unwrap(),
        CatalogStatus {
            total: 0,
            version: None,
            seeded: false
        }
    );
}
