CREATE TABLE web_login_links(
  guild TEXT NOT NULL,
  actor TEXT NOT NULL,
  key_hash TEXT NOT NULL UNIQUE,
  expires INTEGER NOT NULL,
  PRIMARY KEY(guild,actor)
);

CREATE TABLE web_logins(
  key_hash TEXT PRIMARY KEY NOT NULL,
  guild TEXT NOT NULL,
  actor TEXT NOT NULL,
  expires INTEGER NOT NULL
);
