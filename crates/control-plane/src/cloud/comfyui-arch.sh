#!/usr/bin/env bash
set -Eeuo pipefail
umask 027

exec > >(tee -a /var/log/kepler-comfyui-install.log) 2>&1
trap 'echo "ComfyUI setup failed at line $LINENO"' ERR

STATE_DIR=/var/lib/kepler
COMFY_HOME=/opt/comfyui
COMFY_ROOT="$COMFY_HOME/workspace"
DRIVER_MARKER="$STATE_DIR/arch-nvidia-driver-installed"
READY_MARKER="$STATE_DIR/arch-comfyui-ready"

install -d -m 0750 "$STATE_DIR"

if [[ ! -f /etc/arch-release ]]; then
  echo "This profile requires an Arch Linux image." >&2
  exit 20
fi

if [[ ! -f "$DRIVER_MARKER" ]]; then
  pacman -Syu --noconfirm
  kernel_pkgbase="$(cat "/usr/lib/modules/$(uname -r)/pkgbase" 2>/dev/null || echo linux)"
  pacman -S --needed --noconfirm "$kernel_pkgbase-headers" nvidia-open-dkms nvidia-utils git uv aria2 curl ca-certificates
  mkinitcpio -P
  touch "$DRIVER_MARKER"
  systemctl reboot
  exit 0
fi

if [[ -f "$READY_MARKER" ]]; then
  systemctl enable --now comfyui.service
  exit 0
fi

for attempt in {1..30}; do
  if nvidia-smi >/dev/null 2>&1; then
    break
  fi
  if [[ "$attempt" == 30 ]]; then
    echo "NVIDIA driver did not become ready after reboot." >&2
    exit 21
  fi
  sleep 2
done

if ! id comfyui >/dev/null 2>&1; then
  useradd --system --create-home --home-dir "$COMFY_HOME" --shell /usr/bin/nologin comfyui
fi
install -d -o comfyui -g comfyui "$COMFY_HOME" "$COMFY_ROOT"

runuser -u comfyui -- env HOME="$COMFY_HOME" uv python install 3.12
if [[ ! -x "$COMFY_HOME/.local/bin/comfy" ]]; then
  runuser -u comfyui -- env HOME="$COMFY_HOME" uv tool install --python 3.12 "comfy-cli==1.10.4"
fi

if [[ ! -f "$COMFY_ROOT/main.py" ]]; then
  runuser -u comfyui -- env HOME="$COMFY_HOME" "$COMFY_HOME/.local/bin/comfy" --workspace="$COMFY_ROOT" install --version latest --nvidia --cuda-version 12.9 --fast-deps
fi

install_model() {
  local directory="$1"
  local filename="$2"
  local url="$3"
  install -d -o comfyui -g comfyui "$COMFY_ROOT/models/$directory"
  if [[ ! -s "$COMFY_ROOT/models/$directory/$filename" ]]; then
    runuser -u comfyui -- aria2c \
      --allow-overwrite=false --auto-file-renaming=false \
      --continue=true --max-connection-per-server=8 --split=8 \
      --dir="$COMFY_ROOT/models/$directory" \
      --out="$filename" "$url"
  fi
}

install_model "diffusion_models" \
  "wan2.2_ti2v_5B_fp16.safetensors" \
  "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/diffusion_models/wan2.2_ti2v_5B_fp16.safetensors"
install_model "text_encoders" \
  "umt5_xxl_fp8_e4m3fn_scaled.safetensors" \
  "https://huggingface.co/Comfy-Org/Wan_2.1_ComfyUI_repackaged/resolve/main/split_files/text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors"
install_model "vae" \
  "wan2.2_vae.safetensors" \
  "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/vae/wan2.2_vae.safetensors"

install -d -o comfyui -g comfyui "$COMFY_HOME/workflows"
runuser -u comfyui -- aria2c \
  --allow-overwrite=true --auto-file-renaming=false \
  --dir="$COMFY_HOME/workflows" \
  --out="wan2.2-5b-ti2v.json" \
  "https://raw.githubusercontent.com/Comfy-Org/workflow_templates/refs/heads/main/templates/video_wan2_2_5B_ti2v.json"

cat >/etc/systemd/system/comfyui.service <<'UNIT'
[Unit]
Description=ComfyUI on Arch Linux
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=comfyui
Group=comfyui
WorkingDirectory=/opt/comfyui/workspace
Environment=HOME=/opt/comfyui
Environment=PYTHONUNBUFFERED=1
ExecStart=/opt/comfyui/.local/bin/comfy --workspace=/opt/comfyui/workspace launch -- --listen 127.0.0.1 --port 8188 --reserve-vram 1 --cache-lru 10 --enable-manager
Restart=on-failure
RestartSec=10
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/opt/comfyui

[Install]
WantedBy=multi-user.target
UNIT

chown -R comfyui:comfyui "$COMFY_HOME"
systemctl daemon-reload
systemctl enable --now comfyui.service
touch "$READY_MARKER"
echo "ComfyUI is ready on 127.0.0.1:8188"
