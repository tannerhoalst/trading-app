"""Train fixed CPU reference models. Evaluation features are used only for parity."""
import json
import sys

import lightgbm as lgb
import numpy as np


def export_node(node, root_count):
    if "split_index" in node:
        if node["decision_type"] != "<=" or node["missing_type"] != "None":
            raise ValueError("Unsupported split semantics")
        return {
            "feature": node["split_feature"], "threshold": node["threshold"],
            "left": export_node(node["left_child"], None),
            "right": export_node(node["right_child"], None),
        }
    return {
        "count": node.get("leaf_count", root_count),
        "intercept": node.get("leaf_const", node["leaf_value"]),
        "features": node.get("leaf_features", []), "coefficients": node.get("leaf_coeff", []),
    }


def train(data):
    if lgb.__version__ != "4.6.0":
        raise ValueError("Install the pinned trading-lab requirements")
    x = np.asarray(data["train_x"], dtype=np.float64)
    y = np.asarray(data["train_y"], dtype=np.float64)
    probes = np.asarray(data["probe_x"], dtype=np.float64)
    for name in ("gbdt_constant", "gbdt_linear"):
        params = dict(objective="regression", boosting="gbdt", linear_tree=name == "gbdt_linear",
                      min_data_in_leaf=data["min_leaf_rows"], num_leaves=7, learning_rate=0.05,
                      linear_lambda=1.0, use_missing=False, seed=17, deterministic=True,
                      force_col_wise=True, num_threads=1, verbosity=-1)
        booster = lgb.train(params, lgb.Dataset(x, label=y), num_boost_round=32)
        # Exercise native serialization as well as portable inference.
        restored = lgb.Booster(model_str=booster.model_to_string())
        native = booster.predict(probes, num_threads=1)
        np.testing.assert_array_equal(native, restored.predict(probes, num_threads=1))
        trees = [export_node(t["tree_structure"], len(y)) for t in restored.dump_model()["tree_info"]]
        yield name, dict(booster=dict(library="lightgbm", version=lgb.__version__, rounds=32,
                                     parameters=params, trees=trees), predictions=native.tolist())


if __name__ == "__main__":
    json.dump(dict(train(json.load(sys.stdin))), sys.stdout, allow_nan=False)
