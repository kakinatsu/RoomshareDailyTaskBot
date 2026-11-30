CREATE TABLE billing_rule_ending_posts (
  guild TEXT NOT NULL,
  rule INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sending','sent','failed')),
  message_id TEXT,
  PRIMARY KEY(guild, rule),
  FOREIGN KEY(guild, rule) REFERENCES billing_rule_endings(guild, rule)
);
