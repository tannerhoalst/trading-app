// Keep exact duplicate/conflict detection across a long tape. SQLite's temporary
// database is unlinked on close and can spill to disk without growing the JS heap.
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);

export class EventIndex {
	constructor(memoryLimit = 65536) {
		this.memory = new Map();
		this.memoryLimit = memoryLimit;
	}
	get(id) {
		return this.db ? this.lookup.get(id)?.digest : this.memory.get(id);
	}
	has(id) {
		return this.get(id) !== undefined;
	}
	set(id, digest) {
		if (!this.db && this.memory.size >= this.memoryLimit) {
			const { DatabaseSync } = require("node:sqlite");
			this.db = new DatabaseSync("");
			this.db.exec(
				"CREATE TABLE events (id TEXT PRIMARY KEY, digest TEXT NOT NULL) WITHOUT ROWID; BEGIN",
			);
			this.lookup = this.db.prepare("SELECT digest FROM events WHERE id = ?");
			this.insert = this.db.prepare("INSERT INTO events VALUES (?, ?)");
			for (const [key, value] of this.memory) this.insert.run(key, value);
			this.memory.clear();
		}
		if (this.db) this.insert.run(id, digest);
		else this.memory.set(id, digest);
	}
	close() {
		this.db?.close();
	}
}
