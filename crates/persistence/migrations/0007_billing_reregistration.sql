CREATE TABLE billing_occurrence_records_next (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL, record TEXT NOT NULL,
  PRIMARY KEY(guild,record),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month),
  FOREIGN KEY(guild,record) REFERENCES ledger_records(guild,record)
);

INSERT INTO billing_occurrence_records_next(guild,rule,month,record) SELECT guild,rule,month,record FROM billing_occurrence_records;

DROP TABLE billing_occurrence_records;

ALTER TABLE billing_occurrence_records_next RENAME TO billing_occurrence_records;

CREATE INDEX billing_occurrence_records_month ON billing_occurrence_records(guild,rule,month);

CREATE TRIGGER billing_occurrence_records_no_update BEFORE UPDATE ON billing_occurrence_records BEGIN SELECT RAISE(ABORT,'immutable billing_occurrence_records'); END;

CREATE TRIGGER billing_occurrence_records_no_delete BEFORE DELETE ON billing_occurrence_records BEGIN SELECT RAISE(ABORT,'immutable billing_occurrence_records'); END;

CREATE TABLE billing_skips_next (
  ordinal INTEGER PRIMARY KEY,
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL,
  actor TEXT NOT NULL, at INTEGER NOT NULL, title TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  through_seq INTEGER NOT NULL CHECK(through_seq>=0),
  UNIQUE(guild,confirmation),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month)
);

INSERT INTO billing_skips_next(ordinal,guild,rule,month,actor,at,title,confirmation,through_seq) SELECT rowid,guild,rule,month,actor,at,title,confirmation,through_seq FROM billing_skips;

DROP TABLE billing_skips;

ALTER TABLE billing_skips_next RENAME TO billing_skips;

CREATE INDEX billing_skips_month ON billing_skips(guild,rule,month);

CREATE TRIGGER billing_skips_no_update BEFORE UPDATE ON billing_skips BEGIN SELECT RAISE(ABORT,'immutable billing_skips'); END;

CREATE TRIGGER billing_skips_no_delete BEFORE DELETE ON billing_skips BEGIN SELECT RAISE(ABORT,'immutable billing_skips'); END;
