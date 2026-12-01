import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

export function trainBoosters(train, probes, minLeafRows) {
	const local = fileURLToPath(
		new URL("../../target/trading-lab-python/bin/python", import.meta.url),
	);
	const python =
		process.env.TRADING_LAB_PYTHON || (existsSync(local) ? local : "python3");
	const script = fileURLToPath(new URL("./train_boosters.py", import.meta.url));
	const child = spawnSync(python, [script], {
		input: JSON.stringify({
			train_x: train.map((r) => r.x),
			train_y: train.map((r) => r.y),
			probe_x: probes,
			min_leaf_rows: minLeafRows,
		}),
		encoding: "utf8",
		maxBuffer: 128 * 1024 * 1024,
		env: { ...process.env, OPENBLAS_NUM_THREADS: "1", OMP_NUM_THREADS: "1" },
	});
	if (child.error) throw child.error;
	if (child.status !== 0)
		throw new Error("LightGBM trainer failed: " + child.stderr);
	return JSON.parse(child.stdout);
}
