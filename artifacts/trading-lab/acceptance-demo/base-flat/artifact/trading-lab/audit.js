import fs from "node:fs";
import path from "node:path";
import { StringDecoder } from "node:string_decoder";
import { canonical, hash } from "./canonical.js";
export function syncDirectory(directory) {
	const fd = fs.openSync(directory, "r");
	try {
		fs.fsyncSync(fd);
	} finally {
		fs.closeSync(fd);
	}
}
export function* readAudit(directory) {
	const fd = fs.openSync(path.join(directory, "audit.jsonl"), "r");
	const decoder = new StringDecoder("utf8");
	const buffer = Buffer.alloc(65536);
	let pending = "",
		previous = hash(
			JSON.parse(fs.readFileSync(path.join(directory, "run.json"), "utf8")),
		),
		sequence = 0;
	try {
		while (true) {
			const size = fs.readSync(fd, buffer, 0, buffer.length, null);
			if (!size) break;
			pending += decoder.write(buffer.subarray(0, size));
			let newline;
			while ((newline = pending.indexOf("\n")) >= 0) {
				const line = pending.slice(0, newline);
				pending = pending.slice(newline + 1);
				if (Buffer.byteLength(line) > 64 * 1024 * 1024)
					throw new Error("Oversized audit record");
				const record = JSON.parse(line),
					{ checksum, ...body } = record;
				if (
					body.sequence !== ++sequence ||
					body.previous !== previous ||
					hash(body) !== checksum
				)
					throw new Error("Corrupt audit chain");
				previous = checksum;
				yield record;
			}
			if (Buffer.byteLength(pending) > 64 * 1024 * 1024)
				throw new Error("Oversized audit record");
		}
		pending += decoder.end();
		if (pending)
			throw new Error(
				"Torn audit tail: restore or inspect; refusing automatic truncation",
			);
	} finally {
		fs.closeSync(fd);
	}
}
export class Audit {
	constructor(directory, metadata, { resume = false } = {}) {
		this.directory = directory;
		if (!resume) {
			fs.mkdirSync(directory, { recursive: false });
			syncDirectory(path.dirname(directory));
		}
		const lockPath = path.join(directory, "writer.lock");
		this.lockPath = lockPath;
		const lock = fs.openSync(lockPath, "wx");
		try {
			fs.writeFileSync(
				lock,
				canonical({ pid: process.pid, started_at_ms: Date.now() }),
			);
			fs.fsyncSync(lock);
		} catch (error) {
			fs.unlinkSync(lockPath);
			throw error;
		} finally {
			fs.closeSync(lock);
		}
		try {
			const manifest = path.join(directory, "run.json");
			if (resume) {
				if (fs.readFileSync(manifest, "utf8") !== canonical(metadata) + "\n")
					throw new Error("Resume identity mismatch");
				let last;
				for (const record of readAudit(directory)) last = record;
				this.sequence = last?.sequence ?? 0;
				this.previous = last?.checksum ?? hash(metadata);
			} else {
				const fd = fs.openSync(manifest, "wx");
				try {
					fs.writeFileSync(fd, canonical(metadata) + "\n");
					fs.fsyncSync(fd);
				} finally {
					fs.closeSync(fd);
				}
				this.sequence = 0;
				this.previous = hash(metadata);
			}
			this.records = () => readAudit(directory);
			this.fd = fs.openSync(
				path.join(directory, "audit.jsonl"),
				resume ? "a" : "wx",
			);
			syncDirectory(directory);
		} catch (error) {
			if (this.fd !== undefined) {
				fs.closeSync(this.fd);
				this.fd = undefined;
			}
			fs.unlinkSync(lockPath);
			throw error;
		}
	}
	append(payload) {
		const body = {
			sequence: this.sequence + 1,
			previous: this.previous,
			payload,
		};
		const checksum = hash(body),
			bytes = Buffer.from(canonical({ ...body, checksum }) + "\n");
		if (bytes.length > 64 * 1024 * 1024)
			throw new Error("Oversized audit record");
		let offset = 0;
		while (offset < bytes.length) {
			const written = fs.writeSync(this.fd, bytes, offset);
			if (written <= 0) throw new Error("Audit write made no progress");
			offset += written;
		}
		fs.fsyncSync(this.fd);
		this.sequence++;
		this.previous = checksum;
	}
	close() {
		if (this.fd !== undefined) {
			fs.closeSync(this.fd);
			this.fd = undefined;
			fs.unlinkSync(this.lockPath);
			syncDirectory(this.directory);
		}
	}
}
export function immutableReport(directory, name, value) {
	const fd = fs.openSync(path.join(directory, name), "wx");
	try {
		fs.writeFileSync(fd, canonical(value) + "\n");
		fs.fsyncSync(fd);
	} finally {
		fs.closeSync(fd);
	}
	syncDirectory(directory);
}
export function recoverLock(directory) {
	const lockPath = path.join(directory, "writer.lock"),
		lock = JSON.parse(fs.readFileSync(lockPath, "utf8"));
	if (!Number.isSafeInteger(lock.pid) || lock.pid < 2)
		throw new Error("Invalid writer identity");
	try {
		process.kill(lock.pid, 0);
		throw new Error("Writer is still alive");
	} catch (error) {
		if (error.code !== "ESRCH") throw error;
	}
	let last;
	for (const record of readAudit(directory)) last = record;
	immutableReport(directory, `lock-recovery-${Date.now()}.json`, {
		previous_writer: lock,
		last_checksum: last?.checksum ?? null,
	});
	fs.unlinkSync(lockPath);
	return { recovered: true, last_sequence: last?.sequence ?? 0 };
}
