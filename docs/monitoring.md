# Watch a local pipeline run

The optional Compose overlay polls the API and collector every 15 seconds. Grafana is available only on the host loopback port. Prometheus has no published port. It receives the viewer token as a Compose secret and sends it only to the API. The collector metrics port remains unpublished.

Use a recent Docker Compose v2 and the existing pipeline setup. Run the following from the repository root in Bash. Choose a separate local Grafana password. Keep the same password available for subsequent overlay commands.

```bash
python scripts/setup.py
read -rs -p "Local Grafana password: " GRAFANA_PASSWORD
export GRAFANA_PASSWORD
docker compose -f compose.yaml -f deploy/monitoring.yaml up -d
```

Open [Pipeline health](http://127.0.0.1:3001/d/ulpf-health) and sign in as `admin`. Allow two minutes for rate panels to fill. Set `GRAFANA_PORT` to change the host port. Prometheus retains up to 24 hours with a 512 MB storage target. This stack is for disposable local monitoring.

| Observation | Investigation |
| --- | --- |
| A scrape is down | Check service health and the API viewer token before interpreting gaps as zero. |
| HTTP and syslog rates increase while lag rises | Compare archive throughput with offered load. Inspect broker offsets and disk capacity. |
| Lag stabilizes but pending jobs grow | Inspect worker logs, search availability and object writes. |
| UDP drops or rejected frames rise | Verify sender rate, framing and collector capacity. |

[Alert rules](../deploy/monitoring/alerts.yml) cover target availability, archive health, persistent job errors and UDP drops. They evaluate locally without external notifications. Use Grafana Explore with the query `ALERTS` to see pending or firing rules.

CI starts the real monitoring containers against [synthetic metrics](../deploy/monitoring/fixture.py), validates Prometheus configuration and queries both targets through Grafana. The smoke test checks dashboard provisioning and credential routing. It does not exercise the full broker or measure throughput.

To stop monitoring while leaving the pipeline running, use `docker compose -f compose.yaml -f deploy/monitoring.yaml stop prometheus grafana`. The collector binding remains active inside the container until you recreate it using the base configuration.
