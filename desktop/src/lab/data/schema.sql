CREATE TABLE IF NOT EXISTS data_sets (
    id INTEGER PRIMARY KEY,
    family INTEGER REFERENCES data_sets(id),
    version INTEGER NOT NULL,
    snapshot TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS data_set_version ON data_sets(COALESCE(family,id),version);
CREATE TABLE IF NOT EXISTS data_bars (
    dataset INTEGER NOT NULL REFERENCES data_sets(id),
    symbol TEXT NOT NULL,
    day TEXT NOT NULL,
    suspended INTEGER NOT NULL,
    open REAL,
    high REAL,
    low REAL,
    close REAL,
    volume REAL,
    line INTEGER,
    raw TEXT,
    PRIMARY KEY(dataset,symbol,day)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS data_pools (
    id INTEGER PRIMARY KEY,
    family INTEGER REFERENCES data_pools(id),
    version INTEGER NOT NULL,
    snapshot TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS data_pool_version ON data_pools(COALESCE(family,id),version);
CREATE TABLE IF NOT EXISTS data_strategies (
    id INTEGER PRIMARY KEY,
    family INTEGER REFERENCES data_strategies(id),
    version INTEGER NOT NULL,
    snapshot TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS data_strategy_version ON data_strategies(COALESCE(family,id),version);
CREATE TABLE IF NOT EXISTS data_projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    dataset INTEGER NOT NULL REFERENCES data_sets(id),
    pool INTEGER NOT NULL REFERENCES data_pools(id),
    strategy INTEGER NOT NULL REFERENCES data_strategies(id),
    date TEXT NOT NULL,
    symbol TEXT NOT NULL,
    run INTEGER
);
CREATE TABLE IF NOT EXISTS data_workspace (
    id INTEGER PRIMARY KEY CHECK(id=1),
    active INTEGER NOT NULL REFERENCES data_projects(id),
    sample_pool INTEGER NOT NULL REFERENCES data_pools(id),
    sample_strategy INTEGER NOT NULL REFERENCES data_strategies(id)
);
