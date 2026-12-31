ALTER TABLE expense_versions ADD COLUMN expense_date TEXT CHECK(expense_date IS NULL OR expense_date GLOB '2[0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]');
