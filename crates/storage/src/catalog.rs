//! Bundled, global medicine reference data, separate from tenant medicine masters.
//!
//! Seeding is explicit, resumable, and never part of [`Database::connect`].
//! Callers should spawn it after their UI becomes responsive, then surface errors
//! and progress. Only bounded batches are decompressed on Tokio's blocking pool.

use std::io::{BufRead, BufReader, Read};

use flate2::read::GzDecoder;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool, sqlite::SqliteRow};

use crate::{Database, StorageError};

/// Version of the medicine reference catalogue embedded in this executable.
pub const CATALOG_VERSION: i64 = 1;

const CATALOG_GZIP: &[u8] = include_bytes!("../data/medicine_catalog.tsv.gz");
const HEADER: &str = "name\tmrp_paise\tmanufacturer\tpack\tcomposition";
const BATCH_SIZE: usize = 1_000;
const MAX_SEARCH_RESULTS: u32 = 50;

/// A reference product; clinical, tax, batch, and pack-conversion data need confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogMedicine {
    /// Global reference identity, independent of a tenant medicine identity.
    pub id: i64,
    /// Source product/brand name, including strength/form when available.
    pub name: String,
    /// Snapshot MRP in paise for the described pack, not a dispensing unit.
    pub mrp_paise: i64,
    /// Source manufacturer label.
    pub manufacturer: String,
    /// Unverified free-text pack description.
    pub pack: String,
    /// Unverified source ingredients and strengths.
    pub composition: String,
}

/// Cumulative counts from one seed attempt or a completed-version fast path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedReport {
    /// Newly inserted reference products in this invocation.
    pub inserted: u64,
    /// Existing source rows skipped; on a version fast path, stored row count.
    pub skipped: u64,
    /// Imported version, or the already completed version on a fast path.
    pub version: i64,
}

/// Committed row count and durable completion marker for the global catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogStatus {
    /// All committed rows, including batches from an interrupted seed.
    pub total: u64,
    /// Last completed bundle version; `None` before any complete seed.
    pub version: Option<i64>,
    /// Whether this executable's bundled version or a newer one completed.
    pub seeded: bool,
}

impl Database {
    /// Streams the bundled catalogue into global reference tables on explicit request.
    ///
    /// Start this in a background task after displaying the UI. No tenant data
    /// changes, and no work is triggered by opening a database.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CatalogRead`], [`StorageError::InvalidCatalog`],
    /// [`StorageError::CatalogTask`], or a database error. Earlier committed
    /// batches remain resumable; an incomplete version is never marked complete.
    pub async fn seed_medicine_catalog(&self) -> Result<SeedReport, StorageError> {
        seed_medicine_catalog(&self.pool).await
    }

    /// Seeds reference products and reports cumulative counts after committed batches.
    ///
    /// Keep `on_progress` fast and marshal UI updates onto the UI thread. The
    /// callback also runs after completion or a completed-version fast path.
    ///
    /// # Errors
    ///
    /// Returns the same decoding, validation, task, and database errors as
    /// [`Self::seed_medicine_catalog`].
    pub async fn seed_medicine_catalog_with_progress<F>(
        &self,
        on_progress: F,
    ) -> Result<SeedReport, StorageError>
    where
        F: FnMut(SeedReport) + Send,
    {
        seed_medicine_catalog_with_progress(&self.pool, on_progress).await
    }

    /// Reads global catalogue counts and the completed bundle version.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCatalog`] for an invalid version marker,
    /// or a database error if counts/settings cannot be read.
    pub async fn catalog_status(&self) -> Result<CatalogStatus, StorageError> {
        catalog_status(&self.pool).await
    }

    /// Searches reference products with name-prefix matches before substring matches.
    ///
    /// Requires purchasing or inventory permission. As with other storage APIs,
    /// `None` is a trusted system context; interactive callers must supply an
    /// actor. Empty/whitespace queries and zero limits return no rows; the limit
    /// is capped at 50. `%`, `_`, and `\` are literal search characters.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor lacking both permissions,
    /// or a database error if roles or products cannot be read.
    pub async fn search_medicine_catalog(
        &self,
        query: &str,
        limit: u32,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<CatalogMedicine>, StorageError> {
        self.require_purchase_or_inventory(actor_user_id).await?;
        search_catalog(&self.pool, query, limit).await
    }

    /// Loads a reference product by global ID, or `None` if it does not exist.
    ///
    /// Requires purchasing or inventory permission, with `None` reserved for
    /// trusted system callers just as in [`Self::search_medicine_catalog`].
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor lacking both permissions,
    /// or a database error if roles or the reference product cannot be read.
    pub async fn get_catalog_medicine(
        &self,
        id: i64,
        actor_user_id: Option<&str>,
    ) -> Result<Option<CatalogMedicine>, StorageError> {
        self.require_purchase_or_inventory(actor_user_id).await?;
        sqlx::query(
            "SELECT id, name, mrp_paise, manufacturer, pack, composition
             FROM medicine_catalog WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(catalog_medicine)
        .transpose()
    }
}

/// Seeds the embedded catalogue without touching tenant medicines or startup flow.
///
/// This explicit installation task is available before onboarding. Run it in a
/// background task; completed bundle versions skip decompression entirely.
///
/// # Errors
///
/// Returns [`StorageError::CatalogRead`], [`StorageError::InvalidCatalog`],
/// [`StorageError::CatalogTask`], or a database error. Successfully committed
/// batches are retained for a safe retry.
pub async fn seed_medicine_catalog(pool: &SqlitePool) -> Result<SeedReport, StorageError> {
    seed_medicine_catalog_with_progress(pool, |_| {}).await
}

/// Seeds the bundled catalogue, reporting committed batches and final completion.
///
/// `on_progress` receives cumulative counts and must return quickly. An
/// intermediate report's version is not a durable completion marker; consult
/// [`catalog_status`] for that. No background task is detached by this function.
///
/// # Errors
///
/// Returns the same decoding, validation, task, and database errors as
/// [`seed_medicine_catalog`].
pub async fn seed_medicine_catalog_with_progress<F>(
    pool: &SqlitePool,
    on_progress: F,
) -> Result<SeedReport, StorageError>
where
    F: FnMut(SeedReport) + Send,
{
    seed_catalog_from_reader(pool, CATALOG_GZIP, CATALOG_VERSION, on_progress).await
}

/// Reads catalogue row count and durable version, including incomplete-seed state.
///
/// # Errors
///
/// Returns [`StorageError::InvalidCatalog`] for an invalid completed-version
/// setting, or a database error if reference data/settings cannot be read.
pub async fn catalog_status(pool: &SqlitePool) -> Result<CatalogStatus, StorageError> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS total,
                (SELECT value FROM app_settings
                 WHERE setting_key = 'medicine_catalog_version') AS version
         FROM medicine_catalog",
    )
    .fetch_one(pool)
    .await?;
    let version = parse_version(row.try_get("version")?)?;
    Ok(CatalogStatus {
        total: row.try_get("total")?,
        version,
        seeded: version.is_some_and(|version| version >= CATALOG_VERSION),
    })
}

/// Searches global reference data using the existing storage permission gate.
///
/// See [`Database::search_medicine_catalog`] for limits and trusted-system actor
/// semantics. This helper provides the same gate to callers that own a pool.
///
/// # Errors
///
/// Returns [`StorageError::Forbidden`] for an unauthorized actor, or a database
/// error if permissions or reference products cannot be read.
pub async fn search_medicine_catalog(
    pool: &SqlitePool,
    query: &str,
    limit: u32,
    actor_user_id: Option<&str>,
) -> Result<Vec<CatalogMedicine>, StorageError> {
    Database {
        pool: pool.clone(),
        pinned_context: None,
    }
    .search_medicine_catalog(query, limit, actor_user_id)
    .await
}

/// Looks up a global reference ID with the same permissions required by search.
///
/// See [`Database::get_catalog_medicine`] for actor semantics and missing IDs.
///
/// # Errors
///
/// Returns [`StorageError::Forbidden`] for an unauthorized actor, or a database
/// error if roles or the reference product cannot be read.
pub async fn get_catalog_medicine(
    pool: &SqlitePool,
    id: i64,
    actor_user_id: Option<&str>,
) -> Result<Option<CatalogMedicine>, StorageError> {
    Database {
        pool: pool.clone(),
        pinned_context: None,
    }
    .get_catalog_medicine(id, actor_user_id)
    .await
}

fn parse_version(value: Option<String>) -> Result<Option<i64>, StorageError> {
    value
        .map(|value| {
            value
                .parse::<i64>()
                .ok()
                .filter(|version| *version > 0)
                .ok_or_else(|| {
                    StorageError::InvalidCatalog(
                        "medicine_catalog_version must be a positive integer".to_owned(),
                    )
                })
        })
        .transpose()
}

async fn seed_catalog_from_reader<R, F>(
    pool: &SqlitePool,
    gzip: R,
    version: i64,
    mut on_progress: F,
) -> Result<SeedReport, StorageError>
where
    R: Read + Send + 'static,
    F: FnMut(SeedReport) + Send,
{
    let status = catalog_status(pool).await?;
    if let Some(completed) = status.version.filter(|completed| *completed >= version) {
        let report = SeedReport {
            inserted: 0,
            skipped: status.total,
            version: completed,
        };
        on_progress(report);
        return Ok(report);
    }

    let mut reader = CatalogReader {
        input: BufReader::new(GzDecoder::new(gzip)),
        line: String::new(),
        line_number: 0,
        batch: Vec::with_capacity(BATCH_SIZE),
    };
    let mut report = SeedReport {
        inserted: 0,
        skipped: 0,
        version,
    };
    loop {
        reader = tokio::task::spawn_blocking(move || {
            reader.read_batch()?;
            Ok::<_, StorageError>(reader)
        })
        .await??;
        if reader.batch.is_empty() {
            break;
        }
        let inserted = insert_batch(pool, &reader.batch, version).await?;
        report.inserted += inserted;
        report.skipped += u64::try_from(reader.batch.len())
            .map_err(|_| StorageError::InvalidCatalog("batch count overflow".to_owned()))?
            - inserted;
        on_progress(report);
    }

    sqlx::query(
        "INSERT INTO app_settings (setting_key, value)
         VALUES ('medicine_catalog_version', ?)
         ON CONFLICT(setting_key) DO UPDATE
         SET value = CAST(MAX(CAST(app_settings.value AS INTEGER),
                              CAST(excluded.value AS INTEGER)) AS TEXT)",
    )
    .bind(version.to_string())
    .execute(pool)
    .await?;
    on_progress(report);
    Ok(report)
}

struct SeedRow {
    name: String,
    normalized_name: String,
    mrp_paise: i64,
    manufacturer: String,
    pack: String,
    composition: String,
}

struct CatalogReader<R: Read> {
    input: BufReader<GzDecoder<R>>,
    line: String,
    line_number: usize,
    batch: Vec<SeedRow>,
}

impl<R: Read> CatalogReader<R> {
    fn read_batch(&mut self) -> Result<(), StorageError> {
        self.batch.clear();
        if self.line_number == 0 {
            self.read_line()?;
            if self.line.trim_end_matches(['\r', '\n']) != HEADER {
                return Err(StorageError::InvalidCatalog(
                    "unexpected TSV header".to_owned(),
                ));
            }
        }
        while self.batch.len() < BATCH_SIZE {
            if self.read_line()? == 0 {
                break;
            }
            self.batch.push(parse_row(&self.line, self.line_number)?);
        }
        Ok(())
    }

    fn read_line(&mut self) -> Result<usize, StorageError> {
        self.line.clear();
        let bytes = self.input.read_line(&mut self.line)?;
        self.line_number += 1;
        Ok(bytes)
    }
}

fn parse_row(line: &str, line_number: usize) -> Result<SeedRow, StorageError> {
    let mut fields = line.trim_end_matches(['\r', '\n']).split('\t');
    let invalid = || {
        StorageError::InvalidCatalog(format!(
            "line {line_number}: expected five fields, a nonempty name and positive integer MRP"
        ))
    };
    let name = fields.next().ok_or_else(invalid)?;
    let mrp_paise = fields
        .next()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(invalid)?;
    let manufacturer = fields.next().ok_or_else(invalid)?;
    let pack = fields.next().ok_or_else(invalid)?;
    let composition = fields.next().ok_or_else(invalid)?;
    if name.trim().is_empty() || fields.next().is_some() {
        return Err(invalid());
    }
    Ok(SeedRow {
        name: name.to_owned(),
        normalized_name: name.trim().to_lowercase(),
        mrp_paise,
        manufacturer: manufacturer.to_owned(),
        pack: pack.to_owned(),
        composition: composition.to_owned(),
    })
}

async fn insert_batch(
    pool: &SqlitePool,
    batch: &[SeedRow],
    version: i64,
) -> Result<u64, StorageError> {
    let mut query = QueryBuilder::<Sqlite>::new(
        "WITH incoming(name, normalized_name, mrp_paise, manufacturer, pack, composition) AS (",
    );
    query.push_values(batch, |mut values, row| {
        values
            .push_bind(&row.name)
            .push_bind(&row.normalized_name)
            .push_bind(row.mrp_paise)
            .push_bind(&row.manufacturer)
            .push_bind(&row.pack)
            .push_bind(&row.composition);
    });
    query.push(
        ") INSERT INTO medicine_catalog
            (name, normalized_name, mrp_paise, manufacturer, pack, composition, catalog_version)
         SELECT incoming.*, ",
    );
    query.push_bind(version).push(
        " FROM incoming WHERE NOT EXISTS
             (SELECT 1 FROM medicine_catalog AS existing
              WHERE existing.name = incoming.name AND existing.pack = incoming.pack)
          ON CONFLICT(name, pack, catalog_version) DO NOTHING",
    );
    let mut transaction = pool.begin().await?;
    let inserted = query
        .build()
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    transaction.commit().await?;
    Ok(inserted)
}

async fn search_catalog(
    pool: &SqlitePool,
    query: &str,
    limit: u32,
) -> Result<Vec<CatalogMedicine>, StorageError> {
    let query = query.trim();
    let limit = limit.min(MAX_SEARCH_RESULTS);
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let escaped = escape_like(&query.to_lowercase());
    let prefix = format!("{escaped}%");
    let mut rows = sqlx::query(
        r"SELECT id, name, mrp_paise, manufacturer, pack, composition
         FROM medicine_catalog WHERE normalized_name LIKE ? ESCAPE '\'
         ORDER BY normalized_name COLLATE NOCASE, id LIMIT ?",
    )
    .bind(&prefix)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let remaining = i64::from(limit)
        - i64::try_from(rows.len())
            .map_err(|_| StorageError::InvalidCatalog("search count overflow".to_owned()))?;
    if remaining > 0 {
        let contains = format!("%{escaped}%");
        rows.extend(
            sqlx::query(
                r"SELECT id, name, mrp_paise, manufacturer, pack, composition
                 FROM medicine_catalog
                 WHERE normalized_name NOT LIKE ? ESCAPE '\'
                   AND (normalized_name LIKE ? ESCAPE '\'
                        OR composition LIKE ? ESCAPE '\'
                        OR manufacturer LIKE ? ESCAPE '\')
                 ORDER BY normalized_name COLLATE NOCASE, id LIMIT ?",
            )
            .bind(&prefix)
            .bind(&contains)
            .bind(&contains)
            .bind(&contains)
            .bind(remaining)
            .fetch_all(pool)
            .await?,
        );
    }
    rows.iter().map(catalog_medicine).collect()
}

fn escape_like(query: &str) -> String {
    let mut escaped = String::with_capacity(query.len());
    for character in query.chars() {
        if matches!(character, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn catalog_medicine(row: &SqliteRow) -> Result<CatalogMedicine, StorageError> {
    Ok(CatalogMedicine {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        mrp_paise: row.try_get("mrp_paise")?,
        manufacturer: row.try_get("manufacturer")?,
        pack: row.try_get("pack")?,
        composition: row.try_get("composition")?,
    })
}

#[cfg(test)]
mod tests;
