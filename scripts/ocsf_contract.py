"""Build the validator for the event subset emitted by ULPF from upstream 1.9.0."""
import json
import pathlib
import sys

upstream = pathlib.Path(sys.argv[1])
output = pathlib.Path(sys.argv[2])
dictionary = json.loads((upstream / "dictionary.json").read_text(encoding="utf-8"))["attributes"]


def read(path):
    return json.loads((upstream / path).read_text(encoding="utf-8"))


classes = {
    "network": ("network", "network_activity", 4001),
    "dns": ("network", "dns_activity", 4003),
    "http": ("network", "http_activity", 4002),
    "authentication": ("iam", "authentication", 3002),
    "finding": ("findings", "detection_finding", 2004),
}


def event(name, category):
    located = (upstream / f"events/{category}/{name}.json")
    if not located.exists():
        located = upstream / f"events/{name}.json"
    definition = json.loads(located.read_text(encoding="utf-8"))
    lineage = event(definition["extends"], category) if definition.get("extends") else {}
    for key, override in definition["attributes"].items():
        if isinstance(override, dict):
            parent = lineage.get(key, dictionary.get(key, {}))
            lineage[key] = {**parent, **override, "enum": {**parent.get("enum", {}), **override.get("enum", {})}}
    return lineage


def integer(**constraints):
    return {"type": "integer", **constraints}


def nonempty():
    return {"type": "string", "minLength": 1, "maxLength": 4096}


def obj(properties, required=(), **constraints):
    return {"type": "object", "properties": properties, "required": list(required), **constraints}


endpoint = obj({"ip": {"type": "string", "anyOf": [{"format": "ipv4"}, {"format": "ipv6"}]},
                "port": integer(minimum=0, maximum=65535)}, ["ip"])
objects = {
    "src_endpoint": endpoint,
    "dst_endpoint": endpoint,
    "traffic": obj({key: integer(minimum=0, maximum=2**63-1) for key in ["bytes", "bytes_in", "bytes_out"]}),
    "connection_info": obj({"protocol_name": nonempty(), "protocol_num": integer(minimum=0, maximum=255)}),
    "query": obj({"hostname": nonempty(), "type": nonempty()}, ["hostname"]),
    "rcode": nonempty(),
    "http_request": obj({"http_method": nonempty(), "url": obj({"path": nonempty(), "hostname": nonempty()})}),
    "http_response": obj({"code": integer(minimum=100, maximum=599)}),
    "user": obj({"name": nonempty(), "uid": nonempty()}, anyOf=[{"required": ["name"]}, {"required": ["uid"]}]),
    "service": obj({"name": nonempty(), "uid": nonempty()}),
    "finding_info": obj({"uid": nonempty(), "title": nonempty()}, ["uid"]),
}

contract = {}
for name, (category, definition, uid) in classes.items():
    attributes = event(definition, category)
    fields = {key: value for key, value in objects.items() if key in attributes}
    fields.update({
        "activity_id": integer(enum=sorted(int(x) for x in attributes["activity_id"]["enum"])),
        "severity_id": integer(enum=sorted(int(x) for x in dictionary["severity_id"]["enum"])),
        "category_uid": {"const": uid // 1000},
        "class_uid": {"const": uid},
        "type_uid": integer(),
        "time": integer(),
        "metadata": obj({
            "uid": nonempty(), "version": {"const": "1.9.0"},
            "product": obj({"name": nonempty(), "vendor_name": nonempty()}, ["name", "vendor_name"]),
            "profiles": {"type": "array", "items": {"const": "security_control"}},
            "logged_time": integer(),
        }, ["uid", "version", "product"]),
    })
    if "status_id" in attributes:
        fields["status_id"] = integer(enum=sorted(int(x) for x in attributes["status_id"]["enum"]))
    # The projection can opt in to the Security Control profile for these classes.
    if name in {"network", "http"}:
        fields["disposition_id"] = integer(enum=sorted(int(x) for x in dictionary["disposition_id"]["enum"]))
    required = [key for key, attr in attributes.items() if attr.get("requirement") == "required"]
    assert all(key in fields for key in required), (name, required)
    constraints = []
    if name in {"network", "http", "dns"}:
        constraints.append({"anyOf": [{"required": ["src_endpoint"]}, {"required": ["dst_endpoint"]}]})
    if name == "http":
        constraints.append({"anyOf": [{"required": ["http_request"]}, {"required": ["http_response"]}]})
    if name == "authentication":
        constraints.append({"anyOf": [{"required": ["service"]}, {"required": ["dst_endpoint"]}]})
    contract[name] = obj(fields, sorted(required), additionalProperties=False, allOf=constraints) if constraints else obj(
        fields, sorted(required), additionalProperties=False)
output.parent.mkdir(parents=True, exist_ok=True)
output.write_text(json.dumps(contract, sort_keys=True, indent=2) + "\n", encoding="utf-8")
