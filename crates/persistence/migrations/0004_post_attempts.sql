ALTER TABLE ledger_posts ADD COLUMN first_tried INTEGER;

ALTER TABLE ledger_posts ADD COLUMN tried INTEGER;

ALTER TABLE billing_rule_posts ADD COLUMN first_tried INTEGER;

ALTER TABLE billing_rule_posts ADD COLUMN tried INTEGER;

ALTER TABLE billing_rule_ending_posts ADD COLUMN first_tried INTEGER;

ALTER TABLE billing_rule_ending_posts ADD COLUMN tried INTEGER;

ALTER TABLE billing_requests ADD COLUMN first_tried INTEGER;

ALTER TABLE billing_requests ADD COLUMN tried INTEGER;
