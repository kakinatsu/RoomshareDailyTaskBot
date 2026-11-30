ALTER TABLE tasks ADD COLUMN state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open','done','cancelled'));

ALTER TABLE tasks ADD COLUMN due INTEGER;

UPDATE tasks SET
  state=(SELECT state FROM task_versions WHERE guild=tasks.guild AND task=tasks.id AND revision=tasks.revision),
  due=(SELECT due FROM task_versions WHERE guild=tasks.guild AND task=tasks.id AND revision=tasks.revision);

DROP INDEX tasks_open_order;

CREATE INDEX tasks_open_order ON tasks(guild,state,(due IS NULL),due,created_seq);
