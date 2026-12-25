//! Runs an approved write and keeps what an undo needs.
//!
//! The write is what matters: whenever its rows cannot be saved, it runs the
//! way it did before undo existed, and the reason is reported next to its
//! result.

use tokio::time::timeout;

use super::super::dml_preview::render::{self, quote};
use super::super::dml_preview::statement::{self, Rejection, Statement};
use super::target::{inspect, Target, Which, Write};
use super::{is_supported, plain_error, sql, Stop, Transaction, CAPTURE_TIMEOUT};
use crate::ai_undo::{Captured, Change, NoUndo, Row};
use crate::drivers::driver_trait::DatabaseDriver;
use crate::models::{ConnectionParams, QueryResult};

pub struct WriteCall<'a> {
    pub driver: &'a dyn DatabaseDriver,
    pub params: &'a ConnectionParams,
    /// The approved text. It is sent exactly as it is.
    pub sql: &'a str,
    /// What the text was classified as.
    pub kind: &'a str,
    pub limit: Option<u32>,
    /// The user's setting.
    pub capture: bool,
}

#[derive(Debug)]
pub struct Written {
    pub result: QueryResult,
    pub undo: Result<Box<Captured>, NoUndo>,
}

/// `Err` is the write's own error. It is never sent again after one.
pub async fn execute(call: WriteCall<'_>) -> Result<Written, String> {
    let write = match undoable(&call) {
        Ok(write) => write,
        Err(reason) => return run_plain(&call, reason).await,
    };
    let mut transaction = Transaction::new(call.driver, call.params);
    let before = match timeout(CAPTURE_TIMEOUT, write.read_before(&mut transaction)).await {
        Ok(Ok(before)) => before,
        stopped => {
            let reason = match stopped {
                Ok(Err(Stop::Reason(reason))) => reason,
                Ok(Err(Stop::Failed(error))) => {
                    log::warn!("Undo capture failed before the write: {error}");
                    NoUndo::CaptureFailed
                }
                _ => NoUndo::CaptureFailed,
            };
            // Nothing was written yet, so the write can start over.
            if let Err(error) = transaction.rollback().await {
                log::warn!("Undo capture could not end its transaction: {error}");
            }
            return run_plain(&call, reason).await;
        }
    };

    let result = match transaction.run(call.sql, call.limit).await {
        Ok(result) => result,
        Err(stopped) => {
            let _ = transaction.rollback().await;
            return Err(match stopped {
                Stop::Failed(error) => plain_error(error),
                _ => unknown_outcome(),
            });
        }
    };

    let undo = if before.rows.is_empty() && result.affected_rows == 0 {
        Err(NoUndo::NoRows)
    } else if result.affected_rows != before.rows.len() as u64 {
        Err(NoUndo::MoreRowsChanged)
    } else {
        match timeout(CAPTURE_TIMEOUT, write.read_after(&mut transaction, before)).await {
            Ok(Ok(captured)) => Ok(Box::new(captured)),
            Ok(Err(Stop::Reason(reason))) => Err(reason),
            Ok(Err(Stop::Ended)) => {
                let _ = transaction.rollback().await;
                return Err(unknown_outcome());
            }
            failed => {
                if let Ok(Err(Stop::Failed(error))) = failed {
                    log::warn!("Undo capture failed after the write: {error}");
                }
                // The failed read took the uncommitted write with it. Send it
                // again only when the driver confirms that.
                transaction.rollback().await.map_err(|error| {
                    format!("The write was not committed, and its transaction did not end cleanly: {error}")
                })?;
                return run_plain(&call, NoUndo::CaptureFailed).await;
            }
        }
    };
    transaction.commit().await.map_err(plain_error)?;
    Ok(Written { result, undo })
}

fn unknown_outcome() -> String {
    "The driver ended the transaction of this write unexpectedly. Check the table before running it again.".to_string()
}

async fn run_plain(call: &WriteCall<'_>, reason: NoUndo) -> Result<Written, String> {
    let result = call
        .driver
        .execute_query(call.params, call.sql, call.limit, 1, None)
        .await?;
    Ok(Written {
        result,
        undo: Err(reason),
    })
}

struct UndoableWrite {
    statement: Statement,
    /// The target and `WHERE`, rendered by the preview's grammar.
    source: String,
    assigned: Vec<String>,
}

struct Before {
    target: Target,
    rows: Vec<Row>,
}

/// The checks that need no database.
fn undoable(call: &WriteCall<'_>) -> Result<UndoableWrite, NoUndo> {
    if !call.capture {
        return Err(NoUndo::Disabled);
    }
    if !is_supported(&call.driver.manifest().capabilities) {
        return Err(NoUndo::UnsupportedDriver);
    }
    if call.kind == "ddl" {
        return Err(NoUndo::Ddl);
    }
    let unsupported = |rejection| match rejection {
        Rejection::MultipleStatements => NoUndo::MultipleStatements,
        _ => NoUndo::UnsupportedStatement,
    };
    let statement = statement::parse(call.sql).map_err(unsupported)?;
    let (assigned, filter) = match &statement {
        Statement::Update {
            assignments,
            filter,
            ..
        } => (
            assignments.iter().map(|a| a.column.0.clone()).collect(),
            filter.as_ref(),
        ),
        Statement::Delete { filter, .. } => (Vec::new(), filter.as_ref()),
    };
    let source = render::source(statement.target(), filter).map_err(unsupported)?;
    Ok(UndoableWrite {
        source,
        assigned,
        statement,
    })
}

impl UndoableWrite {
    async fn read_before(&self, transaction: &mut Transaction<'_>) -> Result<Before, Stop> {
        let target = self.statement.target();
        // The locks the statement itself is about to take.
        let (write, lock) = match self.statement {
            Statement::Update { .. } => (
                Write::Update {
                    assigned: &self.assigned,
                },
                "FOR NO KEY UPDATE",
            ),
            Statement::Delete { .. } => (Write::Delete, "FOR UPDATE"),
        };
        let name = render::target_name(target);
        let columns = self.statement.columns();
        let found = inspect(transaction, Which::Named(&name), &write, &columns).await?;
        let range = quote(&target.alias.as_ref().unwrap_or(&target.table).0);
        let read = sql::read_matching(&found.table, &self.source, &range, lock);
        let rows = sql::decode(&transaction.run(&read, None).await?)?.rows;
        Ok(Before {
            target: found,
            rows,
        })
    }

    /// Proves that the write changed exactly the rows read before it: as many
    /// rows as it reported, and each of them written by this transaction.
    async fn read_after(
        &self,
        transaction: &mut Transaction<'_>,
        before: Before,
    ) -> Result<Captured, Stop> {
        let Target { table, settings } = before.target;
        let after = transaction
            .run(&sql::read_by_key(&table, &before.rows, ""), None)
            .await?;
        let after = sql::decode(&after)?;
        let change = match self.statement {
            Statement::Update { .. } => {
                if after.rows.len() != before.rows.len() || !after.ours {
                    return Err(NoUndo::MoreRowsChanged.into());
                }
                Change::Update {
                    assigned: self.assigned.clone(),
                    after: after.rows,
                }
            }
            Statement::Delete { .. } => {
                if !after.rows.is_empty() {
                    return Err(NoUndo::MoreRowsChanged.into());
                }
                Change::Delete
            }
        };
        Ok(Captured {
            table,
            settings,
            change,
            before: before.rows,
        })
    }
}
