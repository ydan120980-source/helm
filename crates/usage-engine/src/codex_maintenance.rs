use super::*;
use crate::time::{iso_from_ms, now_ms};

pub struct CodexMaintenance {
    summary: Value,
    roots: Value,
    rebuilt: Vec<Value>,
    retained: Vec<Value>,
}

impl CodexMaintenance {
    pub fn summary(&self) -> &Value {
        &self.summary
    }

    pub fn matches(&self, store: &Store, id: &str) -> bool {
        self.summary["id"] == id
            && self.summary["sequence"] == store.state["sequence"]
            && self.roots == store.source_roots()["codex"]
    }
}

impl Store {
    pub fn preview_codex_maintenance(&self) -> Result<CodexMaintenance, String> {
        let roots = self.source_roots()["codex"].clone();
        let salt = self.state["salt"]
            .as_str()
            .ok_or("MAINTENANCE_INCOMPLETE")?;
        let mut scan = crate::sources::scan_sources(
            &json!({"codex":roots}),
            salt,
            &mut crate::policy::Audit::new(),
            crate::sources::ScanOptions {
                cache: None,
                prepared: None,
            },
        );
        let result = scan
            .shift_remove("codex")
            .filter(|result| {
                !result.partial && result.errors.is_empty() && !result.records.is_empty()
            })
            .ok_or("MAINTENANCE_INCOMPLETE")?;
        let rebuilt: Vec<_> = result
            .records
            .into_iter()
            .map(|record| {
                let old = record["id"]
                    .as_str()
                    .and_then(|id| self.db.get_record_payload(id));
                old.filter(|old| old["quality"] == "measured" && record["quality"] != "measured")
                    .unwrap_or(record)
            })
            .collect();
        let sessions: HashSet<_> = rebuilt
            .iter()
            .filter_map(|record| record["sessionKey"].as_str())
            .collect();
        let previous = self.db.all_record_values_by_agent("codex")?;
        let retained: Vec<_> = previous
            .iter()
            .filter(|record| {
                !record["sessionKey"]
                    .as_str()
                    .is_some_and(|key| sessions.contains(key))
            })
            .cloned()
            .collect();
        let sum = |records: &[Value]| {
            records
                .iter()
                .map(|record| record["totalTokens"].as_f64().unwrap_or_default())
                .sum::<f64>()
        };
        let previous_tokens = previous
            .iter()
            .map(|record| record["totalTokens"].as_f64().unwrap_or_default())
            .sum::<f64>();
        let summary = json!({"id":uuid_v4(),"sequence":self.state["sequence"],"previousTokens":previous_tokens,
            "rebuiltTokens":sum(&rebuilt),"retainedTokens":sum(&retained),"records":rebuilt.len(),"files":result.file_count,"skipped":result.skipped});
        Ok(CodexMaintenance {
            summary,
            roots,
            rebuilt,
            retained,
        })
    }

    pub fn apply_codex_maintenance(
        &mut self,
        id: &str,
        candidate: &CodexMaintenance,
    ) -> Result<(), String> {
        if !candidate.matches(self, id) {
            return Err("MAINTENANCE_STALE".to_owned());
        }
        for record in candidate.retained.iter().chain(&candidate.rebuilt) {
            if record["id"].as_str().is_none() {
                return Err("MAINTENANCE_INCOMPLETE".to_owned());
            }
        }
        let mut status = self
            .state
            .get("statuses")
            .and_then(|s| s.get("codex"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        status["observedRecords"] = json!(candidate.rebuilt.len());
        status["parserVersion"] = json!("m1-projection/2 + tokscale/4.17.0");
        status["nativeVerification"] = json!("not-run-maintenance-preview");
        status["realSampleVerified"] = Value::Bool(false);
        status["status"] = json!("unverified");
        let now = iso_from_ms(now_ms());
        let sequence = self.state["sequence"]
            .as_u64()
            .and_then(|number| number.checked_add(1))
            .ok_or("MAINTENANCE_INCOMPLETE")?;
        let directory = Path::new(&self.dir);
        let backup = directory.join("backups").join(format!(
            "statistics-before-codex-{}.json",
            now.replace(':', "-")
        ));
        self.db.write_full_json_backup(&backup, &self.state)?;
        self.db.replace_agent_records_for_maintenance(
            "codex",
            &candidate.retained,
            &candidate.rebuilt,
            &status,
            sequence as i64,
            &now,
            &mut self.next_seq_order,
        )?;
        self.state["statuses"]["codex"] = status;
        self.state["sequence"] = json!(sequence);
        self.state["updatedAt"] = json!(now);
        self.snapshot_cache = None;
        self.projection_basis = None;
        self.workbench_cache = None;
        self.persisted_digest = None;
        Ok(())
    }
}
