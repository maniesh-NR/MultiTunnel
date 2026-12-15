import pathlib, subprocess, sys

ck = pathlib.Path(r"C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway\05-integration\deploy-gateway")
bin_src = pathlib.Path(
    r"C:\Users\Maniesh\MultiTunnel\target\x86_64-unknown-linux-gnu\release\mt-retrieval-gateway"
)
key = r"C:\Users\Maniesh\Documents\Cloud VMs\GCP\GCP_PK.key"
ip = pathlib.Path(
    r"C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway\04-gcp-local\natip.txt"
).read_text().strip()

assert bin_src.exists(), f"missing linux binary {bin_src}"

# stage locally first (ranking.json added later if present)
stage = pathlib.Path(r"C:\Users\Maniesh\AppData\Local\Temp\opencode\e75-gw-stage")
stage.mkdir(parents=True, exist_ok=True)
(stage / "bin").mkdir(exist_ok=True)
import shutil
shutil.copy(bin_src, stage / "bin" / "mt-retrieval-gateway")
for name in ["gateway.json", "deploy_gateway.sh", "verify_gateway.sh",
             "mt-retrieval-gateway.service"]:
    shutil.copy(ck / name, stage / name)
ranking = ck / "ranking.json"
if ranking.exists():
    shutil.copy(ranking, stage / "ranking.json")

def scp(src, dst):
    r = subprocess.run(
        ["scp", "-i", key, "-o", "BatchMode=yes", "-o", "ConnectTimeout=20",
         "-o", "StrictHostKeyChecking=yes", str(src), f"maniesh93@{ip}:{dst}"],
        capture_output=True, text=True, timeout=180,
    )
    print("scp", src, "->", dst, "rc", r.returncode, r.stderr[-200:] if r.returncode else "")
    return r.returncode

rc = 0
rc |= scp(stage / "gateway.json", "~/e75-deploy/gateway.json") if False else 0
# ensure remote dir
r = subprocess.run(
    ["ssh", "-i", key, "-o", "BatchMode=yes", "-o", "ConnectTimeout=20",
     "-o", "StrictHostKeyChecking=yes", f"maniesh93@{ip}",
     "mkdir -p ~/e75-deploy/bin"],
    capture_output=True, text=True, timeout=120,
)
print("mkdir rc", r.returncode, r.stderr[-200:])
rc |= scp(stage / "bin" / "mt-retrieval-gateway", "~/e75-deploy/bin/mt-retrieval-gateway")
rc |= scp(stage / "gateway.json", "~/e75-deploy/gateway.json")
if (stage / "ranking.json").exists():
    rc |= scp(stage / "ranking.json", "~/e75-deploy/ranking.json")
rc |= scp(stage / "deploy_gateway.sh", "~/e75-deploy/deploy_gateway.sh")
rc |= scp(stage / "verify_gateway.sh", "~/e75-deploy/verify_gateway.sh")
rc |= scp(stage / "mt-retrieval-gateway.service", "~/e75-deploy/mt-retrieval-gateway.service")
print("UPLOAD RC", rc)
sys.exit(rc)
