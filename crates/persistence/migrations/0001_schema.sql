CREATE TABLE task_form_sessions (
  id TEXT PRIMARY KEY,
  body TEXT NOT NULL CHECK (json_valid(body))
);

CREATE TABLE accounting_form_sessions (
  id TEXT PRIMARY KEY,
  body TEXT NOT NULL CHECK (json_valid(body))
);

CREATE TABLE accounting_members (
  guild TEXT NOT NULL,
  member_no INTEGER NOT NULL CHECK (member_no > 0),
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 32 AND name = trim(name, ' '||char(9)||char(12288)) AND instr(name, char(10)) = 0 AND instr(name, char(13)) = 0 AND instr(name, char(9)) = 0),
  discord_user_id TEXT NOT NULL CHECK (length(discord_user_id) BETWEEN 1 AND 20 AND discord_user_id NOT GLOB '*[^0-9]*' AND discord_user_id NOT GLOB '0*'),
  active INTEGER NOT NULL CHECK (active IN (0, 1)),
  PRIMARY KEY (guild, member_no),
  UNIQUE (guild, discord_user_id)
);

CREATE TABLE accounting_member_changes (
  guild TEXT NOT NULL,
  request TEXT NOT NULL,
  roster_version INTEGER NOT NULL CHECK (roster_version > 0),
  member_no INTEGER NOT NULL CHECK (member_no > 0),
  kind TEXT NOT NULL CHECK (kind IN ('register','rejoin','leave','rename')),
  actor TEXT NOT NULL,
  reason TEXT,
  old_name TEXT,
  new_name TEXT,
  at INTEGER NOT NULL,
  PRIMARY KEY (guild, request),
  UNIQUE (guild, roster_version)
);

CREATE TABLE write_guards (
  ok INTEGER NOT NULL
);

CREATE TABLE tasks (
  guild TEXT NOT NULL,
  id TEXT NOT NULL,
  creator TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  created_seq INTEGER NOT NULL,
  revision INTEGER NOT NULL CHECK (revision > 0),
  PRIMARY KEY (guild, id)
);

CREATE TABLE task_versions (
  guild TEXT NOT NULL, task TEXT NOT NULL, revision INTEGER NOT NULL CHECK (revision > 0),
  title TEXT NOT NULL, description TEXT NOT NULL, due INTEGER,
  state TEXT NOT NULL CHECK (state IN ('open','done','cancelled')),
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (guild, task, revision)
);

CREATE TABLE task_assignees (
  guild TEXT NOT NULL, task TEXT NOT NULL, revision INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK (position >= 0), user TEXT NOT NULL,
  PRIMARY KEY (guild, task, revision, position),
  UNIQUE (guild, task, revision, user),
  FOREIGN KEY (guild, task, revision) REFERENCES task_versions(guild, task, revision)
);

CREATE TABLE task_operations (
  guild TEXT NOT NULL,
  source TEXT NOT NULL CHECK (source IN ('form','interaction')),
  source_id TEXT NOT NULL,
  undo INTEGER NOT NULL CHECK (undo IN (0,1)),
  actor TEXT NOT NULL, task TEXT NOT NULL,
  action TEXT NOT NULL CHECK (action IN ('create','edit','cancel','complete','reopen','undo')),
  expected_revision INTEGER CHECK (expected_revision > 0),
  input TEXT CHECK (input IS NULL OR json_valid(input)),
  reason TEXT,
  created_at INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('awaiting','pending','applied','noop','rejected')),
  rejection TEXT CHECK (rejection IN ('stale','missing','owner','expired','reason','title','description','assignees','deadline')),
  confirmation TEXT,
  PRIMARY KEY (guild, source, source_id, undo),
  CHECK ((status = 'rejected') = (rejection IS NOT NULL)),
  CHECK ((status = 'awaiting') = (confirmation IS NOT NULL)),
  CHECK ((action = 'undo') = (undo = 1))
);

CREATE TABLE task_events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  guild TEXT NOT NULL, source TEXT NOT NULL, source_id TEXT NOT NULL, undo INTEGER NOT NULL,
  task TEXT NOT NULL, revision INTEGER NOT NULL, actor TEXT NOT NULL,
  action TEXT NOT NULL CHECK (action IN ('create','edit','complete','reopen','cancel','undo','undo_create')),
  reason TEXT, at INTEGER NOT NULL,
  UNIQUE (guild, source, source_id, undo),
  UNIQUE (guild, task, revision),
  FOREIGN KEY (guild, source, source_id, undo) REFERENCES task_operations(guild, source, source_id, undo),
  FOREIGN KEY (guild, task, revision) REFERENCES task_versions(guild, task, revision)
);

CREATE TABLE task_posts (
  guild TEXT NOT NULL, task TEXT NOT NULL,
  channel TEXT, message TEXT, published_revision INTEGER CHECK (published_revision > 0),
  dirty INTEGER NOT NULL DEFAULT 1 CHECK (dirty IN (0,1)),
  lock_token TEXT, lock_until INTEGER,
  attempt TEXT, attempted_at INTEGER,
  uncertain INTEGER NOT NULL DEFAULT 0 CHECK (uncertain IN (0,1)),
  PRIMARY KEY (guild, task),
  FOREIGN KEY (guild, task) REFERENCES tasks(guild, id)
);

CREATE TABLE ledger_records (
  guild TEXT NOT NULL,
  record TEXT NOT NULL,
  family TEXT NOT NULL CHECK (family IN ('expense','adjustment')),
  no INTEGER NOT NULL CHECK (no>0),
  PRIMARY KEY(guild,record),
  UNIQUE(guild,family,no)
);

CREATE TABLE accounting_confirmations (
  guild TEXT NOT NULL,
  id TEXT NOT NULL,
  actor TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('register','correct','cancel')),
  family TEXT NOT NULL CHECK(family IN ('expense','adjustment')),
  draft_id TEXT NOT NULL,
  revision INTEGER NOT NULL CHECK(revision>0),
  record_key TEXT NOT NULL,
  expires INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','failed','committed','invalid')),
  PRIMARY KEY(guild,id)
);

CREATE TABLE expense_versions (
  guild TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  amount TEXT NOT NULL CHECK (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*'),
  payer INTEGER NOT NULL,
  payer_name TEXT NOT NULL,
  split TEXT NOT NULL CHECK(split IN ('equal','ratio','amounts')),
  PRIMARY KEY(guild,confirmation),
  FOREIGN KEY (guild,payer) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE expense_people (
  guild TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  member INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  name TEXT NOT NULL,
  PRIMARY KEY(guild,confirmation,member),
  UNIQUE(guild,confirmation,position),
  FOREIGN KEY(guild,confirmation) REFERENCES expense_versions(guild,confirmation),
  FOREIGN KEY (guild,member) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE expense_shares (
  guild TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  member INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  name TEXT NOT NULL,
  weight_n TEXT,
  weight_d TEXT,
  amount TEXT CHECK(amount IS NULL OR amount='0' OR (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*')),
  share_n TEXT NOT NULL,
  share_d TEXT NOT NULL,
  PRIMARY KEY(guild,confirmation,member),
  UNIQUE(guild,confirmation,position),
  CHECK((weight_n IS NULL)=(weight_d IS NULL)),
  FOREIGN KEY(guild,confirmation,member) REFERENCES expense_people(guild,confirmation,member),
  FOREIGN KEY (guild,member) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE adjustment_versions (
  guild TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  increase INTEGER NOT NULL,
  increase_name TEXT NOT NULL,
  decrease INTEGER NOT NULL,
  decrease_name TEXT NOT NULL,
  amount TEXT NOT NULL CHECK (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*'),
  reason TEXT NOT NULL,
  reference_seq INTEGER,
  PRIMARY KEY(guild,confirmation),
  CHECK(increase!=decrease),
  FOREIGN KEY(guild,confirmation) REFERENCES accounting_confirmations(guild,id),
  FOREIGN KEY(guild,reference_seq) REFERENCES ledger_events(guild,seq),
  FOREIGN KEY (guild,increase) REFERENCES accounting_members(guild,member_no),
  FOREIGN KEY (guild,decrease) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE record_changes (
  guild TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  record TEXT NOT NULL,
  previous_seq INTEGER NOT NULL CHECK(previous_seq>0),
  reason_preset TEXT CHECK(reason_preset IN ('mistake','full_refund','no_charge','other')),
  reason_text TEXT NOT NULL,
  settled INTEGER NOT NULL CHECK(settled IN (0,1)),
  PRIMARY KEY(guild,confirmation),
  FOREIGN KEY(guild,confirmation) REFERENCES accounting_confirmations(guild,id),
  FOREIGN KEY(guild,record) REFERENCES ledger_records(guild,record),
  FOREIGN KEY(guild,previous_seq) REFERENCES ledger_events(guild,seq)
);

CREATE TABLE ledger_events (
  guild TEXT NOT NULL,
  seq INTEGER NOT NULL CHECK(seq>0),
  kind TEXT NOT NULL CHECK(kind IN ('expense_registered','expense_corrected','expense_cancelled','adjustment_registered','adjustment_corrected','adjustment_cancelled','settlement_confirmed')),
  actor TEXT NOT NULL,
  at INTEGER NOT NULL,
  confirmation TEXT NOT NULL,
  record TEXT,
  PRIMARY KEY(guild,seq),
  UNIQUE(guild,confirmation),
  CHECK((kind='settlement_confirmed')=(record IS NULL)),
  FOREIGN KEY(guild,record) REFERENCES ledger_records(guild,record)
);

CREATE TABLE ledger_posts (
  guild TEXT NOT NULL,
  seq INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sending','sent','failed')),
  message_id TEXT,
  PRIMARY KEY(guild,seq),
  FOREIGN KEY(guild,seq) REFERENCES ledger_events(guild,seq)
);

CREATE TABLE accounting_drafts (
  guild TEXT NOT NULL,
  actor TEXT NOT NULL,
  version INTEGER NOT NULL CHECK(version>=0),
  draft_id TEXT,
  revision INTEGER CHECK(revision>0),
  edited_at INTEGER,
  form TEXT CHECK(form IS NULL OR json_valid(form)),
  change_record TEXT,
  change_previous_seq INTEGER,
  change_intent TEXT CHECK(change_intent IN ('correct','cancel')),
  change_settled INTEGER CHECK(change_settled IN (0,1)),
  confirmation TEXT,
  PRIMARY KEY(guild,actor),
  CHECK((draft_id IS NULL)=(revision IS NULL) AND (draft_id IS NULL)=(edited_at IS NULL) AND (draft_id IS NULL)=(form IS NULL)),
  CHECK((change_record IS NULL)=(change_previous_seq IS NULL) AND (change_record IS NULL)=(change_intent IS NULL) AND (change_record IS NULL)=(change_settled IS NULL)),
  FOREIGN KEY(guild,change_record) REFERENCES ledger_records(guild,record),
  FOREIGN KEY(guild,change_previous_seq) REFERENCES ledger_events(guild,seq),
  FOREIGN KEY(guild,confirmation) REFERENCES accounting_confirmations(guild,id)
);

CREATE TABLE draft_requests (
  guild TEXT NOT NULL,
  actor TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('adopt','discard','replace')),
  request TEXT NOT NULL,
  replaced_draft_id TEXT,
  replaced_revision INTEGER CHECK(replaced_revision>0),
  draft TEXT CHECK(draft IS NULL OR json_valid(draft)),
  PRIMARY KEY(guild,actor,kind,request),
  CHECK((replaced_draft_id IS NULL)=(replaced_revision IS NULL))
);

CREATE TABLE settlement_plans (
  guild TEXT NOT NULL,
  id TEXT NOT NULL,
  actor TEXT NOT NULL,
  expires INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','discarded','committed')),
  rule_version INTEGER NOT NULL CHECK(rule_version>0),
  through_seq INTEGER NOT NULL CHECK(through_seq>=0),
  previous_seq INTEGER,
  previous_at INTEGER,
  latest_expense_at INTEGER,
  roster_version INTEGER NOT NULL CHECK(roster_version>=0),
  committed_at INTEGER,
  PRIMARY KEY(guild,id),
  CHECK((status='committed')=(committed_at IS NOT NULL)),
  FOREIGN KEY(guild,previous_seq) REFERENCES ledger_events(guild,seq)
);

CREATE TABLE plan_balances (
  guild TEXT NOT NULL,
  plan TEXT NOT NULL,
  member INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  name TEXT NOT NULL,
  discord_user_id TEXT,
  active INTEGER NOT NULL CHECK(active IN (0,1)),
  before_position INTEGER CHECK(before_position>=0),
  before_n TEXT,
  before_d TEXT,
  carry_position INTEGER CHECK(carry_position>=0),
  carry_n TEXT,
  carry_d TEXT,
  PRIMARY KEY(guild,plan,member),
  UNIQUE(guild,plan,position),
  UNIQUE(guild,plan,before_position),
  UNIQUE(guild,plan,carry_position),
  CHECK((before_n IS NULL)=(before_d IS NULL) AND (before_n IS NULL)=(before_position IS NULL)),
  CHECK((carry_n IS NULL)=(carry_d IS NULL) AND (carry_n IS NULL)=(carry_position IS NULL)),
  FOREIGN KEY(guild,plan) REFERENCES settlement_plans(guild,id),
  FOREIGN KEY (guild,member) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE plan_transfers (
  guild TEXT NOT NULL,
  plan TEXT NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  sender INTEGER NOT NULL,
  receiver INTEGER NOT NULL,
  amount TEXT NOT NULL CHECK (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*'),
  PRIMARY KEY(guild,plan,position),
  CHECK(sender!=receiver),
  FOREIGN KEY(guild,plan) REFERENCES settlement_plans(guild,id),
  FOREIGN KEY (guild,sender) REFERENCES accounting_members(guild,member_no),
  FOREIGN KEY (guild,receiver) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE plan_targets (
  guild TEXT NOT NULL,
  plan TEXT NOT NULL,
  seq INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  PRIMARY KEY(guild,plan,seq),
  UNIQUE(guild,plan,position),
  FOREIGN KEY(guild,plan) REFERENCES settlement_plans(guild,id),
  FOREIGN KEY(guild,seq) REFERENCES ledger_events(guild,seq)
);

CREATE TABLE settlements (
  guild TEXT NOT NULL,
  no INTEGER NOT NULL CHECK(no>0),
  seq INTEGER NOT NULL,
  plan TEXT NOT NULL,
  PRIMARY KEY(guild,no),
  UNIQUE(guild,seq),
  UNIQUE(guild,plan),
  FOREIGN KEY(guild,seq) REFERENCES ledger_events(guild,seq),
  FOREIGN KEY(guild,plan) REFERENCES settlement_plans(guild,id)
);

CREATE TABLE settlement_assignments (
  guild TEXT NOT NULL,
  seq INTEGER NOT NULL,
  settlement INTEGER NOT NULL,
  PRIMARY KEY(guild,seq),
  FOREIGN KEY(guild,seq) REFERENCES ledger_events(guild,seq),
  FOREIGN KEY(guild,settlement) REFERENCES settlements(guild,no)
);

CREATE INDEX tasks_open_order ON task_versions(guild,state,(due IS NULL),due,task,revision);

CREATE INDEX task_events_history ON task_events(guild,at DESC,seq DESC);

CREATE INDEX task_events_detail ON task_events(guild,task,at DESC,seq DESC);

CREATE INDEX ledger_record_events ON ledger_events(guild,record,seq);

CREATE INDEX confirmation_draft ON accounting_confirmations(guild,actor,draft_id,revision,status);

CREATE TRIGGER accounting_members_fixed BEFORE UPDATE OF guild, member_no, discord_user_id ON accounting_members BEGIN SELECT RAISE(ABORT,'fixed member identity'); END;

CREATE TRIGGER accounting_members_no_delete BEFORE DELETE ON accounting_members BEGIN SELECT RAISE(ABORT,'members are never deleted'); END;

CREATE TRIGGER accounting_member_changes_no_update BEFORE UPDATE ON accounting_member_changes BEGIN SELECT RAISE(ABORT,'immutable member change'); END;

CREATE TRIGGER accounting_member_changes_no_delete BEFORE DELETE ON accounting_member_changes BEGIN SELECT RAISE(ABORT,'immutable member change'); END;

CREATE TRIGGER ledger_records_no_update BEFORE UPDATE ON ledger_records BEGIN SELECT RAISE(ABORT,'immutable ledger_records'); END;

CREATE TRIGGER ledger_records_no_delete BEFORE DELETE ON ledger_records BEGIN SELECT RAISE(ABORT,'immutable ledger_records'); END;

CREATE TRIGGER ledger_events_no_update BEFORE UPDATE ON ledger_events BEGIN SELECT RAISE(ABORT,'immutable ledger_events'); END;

CREATE TRIGGER ledger_events_no_delete BEFORE DELETE ON ledger_events BEGIN SELECT RAISE(ABORT,'immutable ledger_events'); END;

CREATE TRIGGER expense_versions_no_update BEFORE UPDATE ON expense_versions BEGIN SELECT RAISE(ABORT,'immutable expense_versions'); END;

CREATE TRIGGER expense_versions_no_delete BEFORE DELETE ON expense_versions BEGIN SELECT RAISE(ABORT,'immutable expense_versions'); END;

CREATE TRIGGER expense_people_no_update BEFORE UPDATE ON expense_people BEGIN SELECT RAISE(ABORT,'immutable expense_people'); END;

CREATE TRIGGER expense_people_no_delete BEFORE DELETE ON expense_people BEGIN SELECT RAISE(ABORT,'immutable expense_people'); END;

CREATE TRIGGER expense_shares_no_update BEFORE UPDATE ON expense_shares BEGIN SELECT RAISE(ABORT,'immutable expense_shares'); END;

CREATE TRIGGER expense_shares_no_delete BEFORE DELETE ON expense_shares BEGIN SELECT RAISE(ABORT,'immutable expense_shares'); END;

CREATE TRIGGER adjustment_versions_no_update BEFORE UPDATE ON adjustment_versions BEGIN SELECT RAISE(ABORT,'immutable adjustment_versions'); END;

CREATE TRIGGER adjustment_versions_no_delete BEFORE DELETE ON adjustment_versions BEGIN SELECT RAISE(ABORT,'immutable adjustment_versions'); END;

CREATE TRIGGER record_changes_no_update BEFORE UPDATE ON record_changes BEGIN SELECT RAISE(ABORT,'immutable record_changes'); END;

CREATE TRIGGER record_changes_no_delete BEFORE DELETE ON record_changes BEGIN SELECT RAISE(ABORT,'immutable record_changes'); END;

CREATE TRIGGER plan_balances_no_update BEFORE UPDATE ON plan_balances BEGIN SELECT RAISE(ABORT,'immutable plan_balances'); END;

CREATE TRIGGER plan_balances_no_delete BEFORE DELETE ON plan_balances BEGIN SELECT RAISE(ABORT,'immutable plan_balances'); END;

CREATE TRIGGER plan_transfers_no_update BEFORE UPDATE ON plan_transfers BEGIN SELECT RAISE(ABORT,'immutable plan_transfers'); END;

CREATE TRIGGER plan_transfers_no_delete BEFORE DELETE ON plan_transfers BEGIN SELECT RAISE(ABORT,'immutable plan_transfers'); END;

CREATE TRIGGER plan_targets_no_update BEFORE UPDATE ON plan_targets BEGIN SELECT RAISE(ABORT,'immutable plan_targets'); END;

CREATE TRIGGER plan_targets_no_delete BEFORE DELETE ON plan_targets BEGIN SELECT RAISE(ABORT,'immutable plan_targets'); END;

CREATE TRIGGER settlements_no_update BEFORE UPDATE ON settlements BEGIN SELECT RAISE(ABORT,'immutable settlements'); END;

CREATE TRIGGER settlements_no_delete BEFORE DELETE ON settlements BEGIN SELECT RAISE(ABORT,'immutable settlements'); END;

CREATE TRIGGER settlement_assignments_no_update BEFORE UPDATE ON settlement_assignments BEGIN SELECT RAISE(ABORT,'immutable settlement_assignments'); END;

CREATE TRIGGER settlement_assignments_no_delete BEFORE DELETE ON settlement_assignments BEGIN SELECT RAISE(ABORT,'immutable settlement_assignments'); END;

CREATE TRIGGER draft_requests_no_update BEFORE UPDATE ON draft_requests BEGIN SELECT RAISE(ABORT,'immutable draft_requests'); END;

CREATE TRIGGER draft_requests_no_delete BEFORE DELETE ON draft_requests BEGIN SELECT RAISE(ABORT,'immutable draft_requests'); END;

CREATE TRIGGER accounting_confirmation_snapshot BEFORE UPDATE OF guild,id,actor,kind,family,draft_id,revision,record_key,expires ON accounting_confirmations BEGIN SELECT RAISE(ABORT,'immutable confirmation'); END;

CREATE TRIGGER accounting_confirmations_no_delete BEFORE DELETE ON accounting_confirmations BEGIN SELECT RAISE(ABORT,'immutable confirmation'); END;

CREATE TRIGGER settlement_plan_snapshot BEFORE UPDATE OF guild,id,actor,expires,rule_version,through_seq,previous_seq,previous_at,latest_expense_at,roster_version ON settlement_plans BEGIN SELECT RAISE(ABORT,'immutable plan'); END;

CREATE TRIGGER settlement_plans_no_delete BEFORE DELETE ON settlement_plans BEGIN SELECT RAISE(ABORT,'immutable plan'); END;

CREATE TABLE billing_rules (
  guild TEXT NOT NULL, no INTEGER NOT NULL CHECK(no > 0),
  kind TEXT NOT NULL CHECK(kind IN ('fixed','variable')),
  interval_months INTEGER NOT NULL CHECK(interval_months BETWEEN 1 AND 12),
  first_month TEXT NOT NULL, first_run_date TEXT NOT NULL,
  created_by TEXT NOT NULL, created_at INTEGER NOT NULL, request TEXT NOT NULL,
  PRIMARY KEY(guild,no), UNIQUE(guild,request)
);

CREATE TABLE billing_rule_versions (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, from_month TEXT NOT NULL,
  title TEXT NOT NULL, amount TEXT CHECK(amount IS NULL OR (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*')),
  payer INTEGER NOT NULL, payer_name TEXT NOT NULL,
  split TEXT NOT NULL CHECK(split IN ('equal','ratio','amounts')),
  PRIMARY KEY(guild,rule,from_month),
  FOREIGN KEY(guild,rule) REFERENCES billing_rules(guild,no),
  FOREIGN KEY(guild,payer) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE billing_rule_shares (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, from_month TEXT NOT NULL,
  member INTEGER NOT NULL, position INTEGER NOT NULL CHECK(position>=0), name TEXT NOT NULL,
  weight_n TEXT, weight_d TEXT,
  amount TEXT CHECK(amount IS NULL OR amount='0' OR (amount GLOB '[1-9]*' AND amount NOT GLOB '*[^0-9]*')),
  PRIMARY KEY(guild,rule,from_month,member), UNIQUE(guild,rule,from_month,position),
  CHECK((weight_n IS NULL)=(weight_d IS NULL)),
  FOREIGN KEY(guild,rule,from_month) REFERENCES billing_rule_versions(guild,rule,from_month),
  FOREIGN KEY(guild,member) REFERENCES accounting_members(guild,member_no)
);

CREATE TABLE billing_rule_endings (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, last_month TEXT NOT NULL,
  actor TEXT NOT NULL, at INTEGER NOT NULL, request TEXT NOT NULL,
  PRIMARY KEY(guild,rule), UNIQUE(guild,request),
  FOREIGN KEY(guild,rule) REFERENCES billing_rules(guild,no)
);

CREATE TABLE billing_occurrences (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL, created_at INTEGER NOT NULL,
  PRIMARY KEY(guild,rule,month),
  FOREIGN KEY(guild,rule) REFERENCES billing_rules(guild,no)
);

CREATE TABLE billing_occurrence_records (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL, record TEXT NOT NULL,
  PRIMARY KEY(guild,record), UNIQUE(guild,rule,month),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month),
  FOREIGN KEY(guild,record) REFERENCES ledger_records(guild,record)
);

CREATE TABLE billing_rule_posts (
  guild TEXT NOT NULL, rule INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sending','sent','failed')), message_id TEXT,
  PRIMARY KEY(guild,rule), FOREIGN KEY(guild,rule) REFERENCES billing_rules(guild,no)
);

CREATE TABLE billing_sessions (
  id TEXT PRIMARY KEY, body TEXT NOT NULL CHECK(json_valid(body))
);

CREATE TABLE billing_submissions (
  guild TEXT NOT NULL, actor TEXT NOT NULL, session TEXT NOT NULL,
  draft_id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
  edited_at INTEGER NOT NULL, input TEXT NOT NULL CHECK(json_valid(input)),
  PRIMARY KEY(guild,actor,session)
);

CREATE TRIGGER billing_submissions_no_update BEFORE UPDATE ON billing_submissions BEGIN SELECT RAISE(ABORT,'immutable billing_submissions'); END;

CREATE TRIGGER billing_submissions_no_delete BEFORE DELETE ON billing_submissions BEGIN SELECT RAISE(ABORT,'immutable billing_submissions'); END;

CREATE TRIGGER billing_rules_no_update BEFORE UPDATE ON billing_rules BEGIN SELECT RAISE(ABORT,'immutable billing_rules'); END;

CREATE TRIGGER billing_rules_no_delete BEFORE DELETE ON billing_rules BEGIN SELECT RAISE(ABORT,'immutable billing_rules'); END;

CREATE TRIGGER billing_rule_versions_no_update BEFORE UPDATE ON billing_rule_versions BEGIN SELECT RAISE(ABORT,'immutable billing_rule_versions'); END;

CREATE TRIGGER billing_rule_versions_no_delete BEFORE DELETE ON billing_rule_versions BEGIN SELECT RAISE(ABORT,'immutable billing_rule_versions'); END;

CREATE TRIGGER billing_rule_shares_no_update BEFORE UPDATE ON billing_rule_shares BEGIN SELECT RAISE(ABORT,'immutable billing_rule_shares'); END;

CREATE TRIGGER billing_rule_shares_no_delete BEFORE DELETE ON billing_rule_shares BEGIN SELECT RAISE(ABORT,'immutable billing_rule_shares'); END;

CREATE TRIGGER billing_rule_endings_no_update BEFORE UPDATE ON billing_rule_endings BEGIN SELECT RAISE(ABORT,'immutable billing_rule_endings'); END;

CREATE TRIGGER billing_rule_endings_no_delete BEFORE DELETE ON billing_rule_endings BEGIN SELECT RAISE(ABORT,'immutable billing_rule_endings'); END;

CREATE TRIGGER billing_occurrences_no_update BEFORE UPDATE ON billing_occurrences BEGIN SELECT RAISE(ABORT,'immutable billing_occurrences'); END;

CREATE TRIGGER billing_occurrences_no_delete BEFORE DELETE ON billing_occurrences BEGIN SELECT RAISE(ABORT,'immutable billing_occurrences'); END;

CREATE TRIGGER billing_occurrence_records_no_update BEFORE UPDATE ON billing_occurrence_records BEGIN SELECT RAISE(ABORT,'immutable billing_occurrence_records'); END;

CREATE TRIGGER billing_occurrence_records_no_delete BEFORE DELETE ON billing_occurrence_records BEGIN SELECT RAISE(ABORT,'immutable billing_occurrence_records'); END;

CREATE TRIGGER billing_sessions_no_update BEFORE UPDATE ON billing_sessions BEGIN SELECT RAISE(ABORT,'immutable billing_sessions'); END;

CREATE TRIGGER billing_sessions_no_delete BEFORE DELETE ON billing_sessions BEGIN SELECT RAISE(ABORT,'immutable billing_sessions'); END;

CREATE TABLE billing_skips (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL,
  actor TEXT NOT NULL, at INTEGER NOT NULL, title TEXT NOT NULL,
  confirmation TEXT NOT NULL,
  through_seq INTEGER NOT NULL CHECK(through_seq>=0),
  PRIMARY KEY(guild,rule,month), UNIQUE(guild,confirmation),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month)
);

CREATE TABLE billing_requests (
  guild TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sending','sent','failed')),
  message_id TEXT,
  result_status TEXT NOT NULL DEFAULT 'pending' CHECK(result_status IN ('pending','sending','sent','failed')),
  PRIMARY KEY(guild,rule,month),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month)
);

CREATE TABLE billing_skip_confirmations (
  guild TEXT NOT NULL, id TEXT NOT NULL, actor TEXT NOT NULL, channel TEXT NOT NULL,
  rule INTEGER NOT NULL, month TEXT NOT NULL, expires INTEGER NOT NULL,
  source TEXT NOT NULL CHECK(source IN ('request','detail')),
  PRIMARY KEY(guild,id),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month)
);

CREATE TABLE billing_record_confirmations (
  guild TEXT NOT NULL, confirmation TEXT NOT NULL, rule INTEGER NOT NULL, month TEXT NOT NULL,
  PRIMARY KEY(guild,confirmation),
  FOREIGN KEY(guild,confirmation) REFERENCES accounting_confirmations(guild,id),
  FOREIGN KEY(guild,rule,month) REFERENCES billing_occurrences(guild,rule,month)
);

CREATE TABLE billing_record_names (
  guild TEXT NOT NULL, confirmation TEXT NOT NULL, member INTEGER NOT NULL, name TEXT NOT NULL,
  PRIMARY KEY(guild,confirmation,member),
  FOREIGN KEY(guild,confirmation) REFERENCES accounting_confirmations(guild,id),
  FOREIGN KEY(guild,member) REFERENCES accounting_members(guild,member_no)
);

CREATE TRIGGER billing_skips_no_update BEFORE UPDATE ON billing_skips BEGIN SELECT RAISE(ABORT,'immutable billing_skips'); END;

CREATE TRIGGER billing_skips_no_delete BEFORE DELETE ON billing_skips BEGIN SELECT RAISE(ABORT,'immutable billing_skips'); END;

CREATE TRIGGER billing_skip_confirmations_no_update BEFORE UPDATE ON billing_skip_confirmations BEGIN SELECT RAISE(ABORT,'immutable billing_skip_confirmations'); END;

CREATE TRIGGER billing_skip_confirmations_no_delete BEFORE DELETE ON billing_skip_confirmations BEGIN SELECT RAISE(ABORT,'immutable billing_skip_confirmations'); END;

CREATE TRIGGER billing_record_confirmations_no_update BEFORE UPDATE ON billing_record_confirmations BEGIN SELECT RAISE(ABORT,'immutable billing_record_confirmations'); END;

CREATE TRIGGER billing_record_confirmations_no_delete BEFORE DELETE ON billing_record_confirmations BEGIN SELECT RAISE(ABORT,'immutable billing_record_confirmations'); END;

CREATE TRIGGER billing_record_names_no_update BEFORE UPDATE ON billing_record_names BEGIN SELECT RAISE(ABORT,'immutable billing_record_names'); END;

CREATE TRIGGER billing_record_names_no_delete BEFORE DELETE ON billing_record_names BEGIN SELECT RAISE(ABORT,'immutable billing_record_names'); END;
