// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
// Independent schema-v1 consumer for the compatibility register.
package main

/*
#cgo LDFLAGS: -lsqlite3
#include <sqlite3.h>
#include <stdio.h>
#include <stdlib.h>
static int emit(void *unused,int n,char **cells,char **names) {
    if(n!=1 || !cells[0]) return 1;
    puts(cells[0]);
    return 0;
}
static int snapshot(void) {
    sqlite3 *db=NULL;
    int rc=sqlite3_open_v2(getenv("FIXTURE_PATH"),&db,SQLITE_OPEN_READONLY,NULL);
    if(rc==SQLITE_OK) rc=sqlite3_exec(db,"BEGIN",NULL,NULL,NULL);
    sqlite3_stmt *version=NULL;
    if(rc==SQLITE_OK) rc=sqlite3_prepare_v2(db,"PRAGMA user_version",-1,&version,NULL);
    if(rc==SQLITE_OK && sqlite3_step(version)==SQLITE_ROW) {
        if(sqlite3_column_int64(version,0)!=1) puts("\"Incompatible schema\"");
        else rc=sqlite3_exec(db,getenv("FIXTURE_QUERY"),emit,NULL,NULL);
    }
    sqlite3_finalize(version);
    if(rc!=SQLITE_OK) fprintf(stderr,"%s\n",sqlite3_errmsg(db));
    sqlite3_close(db);
    fflush(stdout);
    return rc;
}
*/
import "C"
import (
	"fmt"
	"os"
	"strconv"
	"strings"
)

func main() {
	ms, err := strconv.ParseInt(os.Args[3], 10, 64)
	if err != nil {
		panic(err)
	}
	clock := fmt.Sprintf("WITH clock(boot,now,utc) AS (VALUES('%s',%d,%d))", strings.ReplaceAll(os.Args[2], "'", "''"), ms, 990000+ms)
	query := "SELECT json_array(user_version) FROM pragma_user_version;" + clock + `
    , gps AS (SELECT s.*,CASE WHEN w.lifecycle='running' AND w.replay_state='complete'
    AND w.boot_id=boot AND s.boot_id=boot AND s.writer_id=w.writer_id AND w.lease_until_ms>=now
    AND c.coverage_state='observing' AND c.boot_id=boot AND c.writer_id=w.writer_id AND c.deadline_ms>=now
    AND (s.valid_until_ms IS NULL OR s.valid_until_ms>=now)
    THEN 'current' ELSE 'stale' END AS freshness,
    CASE WHEN s.boot_id=boot THEN (now-s.observed_ms)/1000 WHEN s.utc_trusted=1 AND utc>=s.observed_utc_ms THEN (utc-s.observed_utc_ms)/1000 END AS age
    FROM slots s CROSS JOIN clock CROSS JOIN history_window w LEFT JOIN coverage c ON c.covered_source=s.source WHERE s.slot='gps')
    SELECT json_array(revision,slot,state,model_key,freshness,CASE freshness WHEN 'current' THEN 'Current' ELSE 'Last known' END,age,binding_gen,method,reason) FROM gps;
    SELECT json_group_array(slot) FROM (SELECT slot FROM slots ORDER BY slot);
    SELECT json_group_array(attachment) FROM (SELECT attachment FROM devices ORDER BY boot_id,attachment);
    SELECT json_array(lifecycle) FROM history_window;` + clock + `
    , sample AS (SELECT r.satellites_used,CASE WHEN r.satellites_used IS NULL THEN 'unavailable'
    WHEN w.boot_id=boot AND w.writer_id=r.writer_id AND r.boot_id=boot AND w.lifecycle='running' AND w.replay_state='complete'
    AND w.lease_until_ms>=now AND r.utc_trusted=1 AND c.coverage_state='observing' AND c.deadline_ms>=now AND c.writer_id=w.writer_id AND c.boot_id=boot
    AND (r.valid_until_ms IS NULL OR r.valid_until_ms>=now) AND utc-r.report_utc_ms BETWEEN 0 AND 3000*r.interval_s
    AND utc-r.sample_utc_ms BETWEEN 0 AND 3000*r.interval_s AND NOT EXISTS(SELECT 1 FROM containers WHERE name='engine' AND runtime IN ('stopped','failed') AND boot_id=boot)
    THEN 'current' ELSE 'stale' END AS freshness FROM history_window w CROSS JOIN clock LEFT JOIN receiver_status r ON r.binding_gen=7 LEFT JOIN coverage c ON c.covered_source='engine')
    SELECT json_array(satellites_used,freshness,CASE freshness WHEN 'current' THEN 'Current' WHEN 'stale' THEN 'Last known' ELSE 'Unavailable' END) FROM sample;
    SELECT json_array(revision,seq,kind,payload_version,json_extract(payload,'$.detail.slot')) FROM events ORDER BY revision,seq; COMMIT;`
	os.Setenv("FIXTURE_PATH", os.Args[1])
	os.Setenv("FIXTURE_QUERY", query)
	if rc := C.snapshot(); rc != 0 {
		os.Exit(int(rc))
	}
}
