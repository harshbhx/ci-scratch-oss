"""Breaks one guard at a time; the named test must then fail."""
import subprocess, sys
A='src-tauri/src/'
B=A+'mcp/background_queries.rs'; J=A+'application/query_jobs.rs'
CASES=[
 ('access after approval', B, '''        let config = current_access(
            &query.source,
            "Access to the connection changed before the query ran, so it did not run.",
        )?;''','''        let config = config::load_trusted_config_from_disk()?;''','access_is_checked_after_approval'),
 ('access before the rows are kept', B, '''        current_access(
            &query.source,
            "Access to the connection changed while the query ran, so its result was discarded.",
        )?;''','','access_is_checked_when_the_query_ends'),
 ('error text of a failed query', B, '        reply.hide_error_unless(may_read(&view.source, config));\n        audit.unlogged = true;','        audit.unlogged = true;','access_is_checked_when_the_query_ends'),
 ('cancel while waiting for approval', B, '            _ = cancel.notified() => return Ok(Cancellable::Stopped),\n            approved','            _ = std::future::pending::<()>() => return Ok(Cancellable::Stopped),\n            approved','a_query_cancelled_while_it_waits_for_approval'),
 ('withdraw the approval', A+'ai_approval.rs', '        let _ = fs::remove_file(pending_file(&self.base, &self.id));\n        let _ = fs::remove_file(decision_file(&self.base, &self.id));\n    }\n}\n\n/// Remove','    }\n}\n\n/// Remove','a_query_cancelled_while_it_waits_for_approval'),
 ('unconfirmed is not cancelled', A+'drivers/cancellable.rs', '''        _ = cancel.notified() => Ok(Cancellable::Unconfirmed(
            "this driver does not report whether a statement stopped".to_string(),
        )),''','        _ = cancel.notified() => Ok(Cancellable::Stopped),','a_plugin_that_cannot_confirm'),
 ('one final state', J, '        if self.ended.is_none() {\n            self.view.state = JobState::CancelRequested;','        if true {\n            self.view.state = JobState::CancelRequested;','a_result_that_comes_before_the_cancel_stays'),
 ('ids of an old session', J, 'self.find(id).filter(|job| !job.forgotten)','self.find(id)','a_new_session'),
 ('active limit', J, 'if active >= self.shared.limits.active','if active >= usize::MAX','only_some'),
 ('time limit', J, '            self.time_out();\n','','the_time_limit_asks'),
 ('sqlite interrupt', A+'drivers/sqlite/cancel.rs', '                    stop.store(true, Ordering::Relaxed);\n                    match tokio','                    match tokio','a_stopped_query_leaves'),
 ('stop on stdin eof', A+'mcp/mod.rs', '    background_queries::stop_all().await;\n','','BIN:closing_stdin_ends'),
 ('stop on sigterm', A+'mcp/termination.rs', '                super::background_queries::stop_all().await;\n','','BIN:sigterm_ends'),
 ('errors on stderr', A+'mcp/result_pages.rs', '        background_queries::CANCEL_TOOL => Some(background_queries::CANCEL_TOOL),\n','','rows_do_not_reach_stderr'),
 ('rows on stderr', A+'mcp/result_pages.rs', '        background_queries::STATUS_TOOL => Some(background_queries::STATUS_TOOL),\n','','rows_do_not_reach_stderr'),
]
bad=0; CASES=CASES[int(sys.argv[1])::4]
for name,path,old,new,test in CASES:
    src=open(path).read()
    if src.count(old)!=1: print('NO MATCH',name,src.count(old)); bad+=1; continue
    open(path,'w').write(src.replace(old,new))
    target,test=(['--test','mcp_background_queries'],test[4:]) if test.startswith('BIN:') else (['--lib'],test)
    p=subprocess.run(['cargo','test','--locked',*target,'--',test],cwd='src-tauri',capture_output=True,text=True)
    open(path,'w').write(src)
    failed=[l for l in p.stdout.splitlines() if l.startswith('test ') and l.endswith('FAILED')]
    print(('fails as it should: ' if failed else 'STILL PASSES: ')+name, failed, '' if failed else p.stderr[-1500:], flush=True); bad+=not failed
sys.exit(bad>0)
