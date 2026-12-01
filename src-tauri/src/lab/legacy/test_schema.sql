CREATE TABLE IF NOT EXISTS lab_runs (
            id INTEGER PRIMARY KEY, plan TEXT NOT NULL, origin TEXT NOT NULL, project INTEGER,
            session INTEGER, parent INTEGER, retry_of INTEGER UNIQUE, attempt INTEGER NOT NULL,
            workflow_version INTEGER, business_key TEXT, source TEXT NOT NULL, status TEXT NOT NULL,
            cancel INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, started_at TEXT,
            finished_at TEXT, error TEXT, dataset INTEGER NOT NULL, pool INTEGER NOT NULL,
            strategy INTEGER NOT NULL, first_day TEXT NOT NULL, last_day TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS lab_runs_status ON lab_runs(status);
        CREATE TABLE IF NOT EXISTS lab_steps (
            run INTEGER NOT NULL REFERENCES lab_runs(id), node TEXT NOT NULL, ordinal INTEGER NOT NULL,
            tool TEXT NOT NULL, version INTEGER NOT NULL, status TEXT NOT NULL, started_at TEXT,
            finished_at TEXT, elapsed_ms INTEGER, input_summary TEXT NOT NULL, output_summary TEXT,
            error TEXT, reused_from INTEGER, PRIMARY KEY(run,node)
        );
        CREATE TABLE IF NOT EXISTS lab_artifacts (
            run INTEGER NOT NULL, node TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(run,node),
            FOREIGN KEY(run,node) REFERENCES lab_steps(run,node)
        );
        CREATE TABLE IF NOT EXISTS lab_flow_drafts (
            id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL,
            plan TEXT NOT NULL, layout TEXT NOT NULL, updated_at TEXT NOT NULL,
            UNIQUE(project,name)
        );
        CREATE TABLE IF NOT EXISTS lab_flow_versions (
            id INTEGER PRIMARY KEY, draft INTEGER NOT NULL REFERENCES lab_flow_drafts(id),
            project INTEGER NOT NULL, name TEXT NOT NULL, version INTEGER NOT NULL,
            plan TEXT NOT NULL, layout TEXT NOT NULL, trial INTEGER NOT NULL REFERENCES lab_runs(id),
            created_at TEXT NOT NULL, UNIQUE(draft,version)
        );
        CREATE INDEX IF NOT EXISTS lab_flow_names ON lab_flow_versions(project,name,id);
        CREATE TABLE IF NOT EXISTS lab_schedules (
            id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL,
            workflow_version INTEGER NOT NULL REFERENCES lab_flow_versions(id),
            pool INTEGER NOT NULL, dataset INTEGER NOT NULL, coverage TEXT NOT NULL,
            time TEXT NOT NULL, enabled INTEGER NOT NULL, last_checked TEXT, last_due TEXT,
            last_run INTEGER, reason TEXT
        );
        CREATE TABLE IF NOT EXISTS lab_formal_runs (
            business_key TEXT PRIMARY KEY, run INTEGER NOT NULL REFERENCES lab_runs(id)
        );
CREATE TABLE IF NOT EXISTS lab_conversations(
        id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL, touched TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS lab_messages(
        id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES lab_conversations(id),
        role TEXT NOT NULL, content TEXT NOT NULL, metadata TEXT NOT NULL, at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS lab_messages_session ON lab_messages(session,id);
