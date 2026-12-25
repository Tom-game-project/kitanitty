#!/bin/sh
# Run Firefox in tuiland in zellij, drag the page around, and check every frame kitanitty shows for
# holes, tears and blinking.
#
#   scripts/flicker.sh solid|busy|earth|URL
#
# TUILAND, ZELLIJ and FIREFOX name the programs. OUT keeps logs and pictures. The session, the
# profile and all settings are temporary; running sessions are not touched.
set -eu
page=${1:-solid}
root=$(cd "$(dirname "$0")/.." && pwd)
tuiland=${TUILAND:-$(command -v tuiland || echo "$HOME/subject/tuiland/target/release/tuiland")}
zellij=${ZELLIJ_BIN:-$(command -v zellij)}
firefox=${FIREFOX:-firefox}
work=$(mktemp -d "${TMPDIR:-/tmp}/kt-flicker.XXXXXX")
out=${OUT:-$work/out}
mkdir -p "$out" "$work/profile" "$work/sock" "$work/cache" "$work/data" "$work/config"
session=ktf$$
cleanup() {
    ZELLIJ_SOCKET_DIR=$work/sock "$zellij" kill-session "$session" >/dev/null 2>&1 || true
    # Only processes of this run have this directory on their command line.
    pkill -f -- "$work/" 2>/dev/null || true
    sleep 1
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

case $page in
solid)
    export KT_FLICKER_SOLID=1 KT_FLICKER_PAGE=6
    cat > "$work/solid.html" <<'HTML'
<!doctype html><title>solid</title><style>html,body,canvas{margin:0;width:100%;height:100%;display:block;overflow:hidden}</style>
<canvas id=c></canvas><script>
const gl=c.getContext('webgl2');let n=0;
(function f(){n++;gl.clearColor((n*37%200+30)/255,(n*91%200+30)/255,(n*53%200+30)/255,1);gl.clear(16384);requestAnimationFrame(f)})()
</script>
HTML
    url=file://$work/solid.html
    ;;
busy)
    # Noise compresses badly, like satellite pictures. The strip on the left has one color.
    export KT_FLICKER_SOLID=1 KT_FLICKER_PAGE=6
    cat > "$work/busy.html" <<'HTML'
<!doctype html><title>busy</title><style>html,body,canvas{margin:0;width:100%;height:100%;display:block;overflow:hidden}</style>
<canvas id=c></canvas><script>
const gl=c.getContext('webgl2');c.width=innerWidth;c.height=innerHeight;gl.viewport(0,0,c.width,c.height);
const sh=(t,s)=>{const x=gl.createShader(t);gl.shaderSource(x,s);gl.compileShader(x);gl.attachShader(p,x)};
const p=gl.createProgram();
sh(gl.VERTEX_SHADER,`#version 300 es
void main(){gl_Position=vec4(vec2(gl_VertexID%2,gl_VertexID/2)*4.-1.,0,1);}`);
sh(gl.FRAGMENT_SHADER,`#version 300 es
precision highp float;uniform float n;out vec4 o;
void main(){vec3 k=mod(n*vec3(37,91,53),200.)/255.+.1;vec2 g=gl_FragCoord.xy;
float r=fract(sin(dot(floor(g/2.),vec2(12.9898,78.233))+n)*43758.5453);
o=vec4(g.x<200.?k:k*.5+r*.4,1);}`);
gl.linkProgram(p);gl.useProgram(p);const u=gl.getUniformLocation(p,'n');let n=0;
(function f(){gl.uniform1f(u,++n%997);gl.drawArrays(gl.TRIANGLES,0,3);requestAnimationFrame(f)})()
</script>
HTML
    url=file://$work/busy.html
    ;;
earth) export KT_FLICKER_ESC=2
    url='https://earth.google.com/web/@35.36,138.73,3000a,30000d,35y,0h,60t,0r' ;;
*) url=$page ;;
esac
cat > "$work/profile/user.js" <<'EOF2'
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("termsofuse.bypassNotification", true);
user_pref("privacy.trackingprotection.enabled", false);
EOF2
cat > "$work/app.sh" <<EOF2
#!/bin/sh
export TUILAND_STATS=1
exec "$tuiland" -l "$out/app.log" ${TUILAND_ARGS:-} "$firefox" --no-remote --profile "$work/profile" "$url" 2>"$out/tuiland.log"
EOF2
chmod +x "$work/app.sh"
cat > "$work/layout.kdl" <<EOF2
layout {
    pane size=1 borderless=true { plugin location="zellij:tab-bar"; }
    pane command="$work/app.sh" close_on_exit=true
    pane size=1 borderless=true { plugin location="zellij:status-bar"; }
}
EOF2
cat > "$work/config/config.kdl" <<EOF2
pane_frames false
show_startup_tips false
show_release_notes false
theme "ansi"
session_serialization false
EOF2
export KT_FLICKER_CMD="exec env ZELLIJ_SOCKET_DIR=$work/sock XDG_CACHE_HOME=$work/cache XDG_DATA_HOME=$work/data \
$zellij --config-dir $work/config --session $session --new-session-with-layout $work/layout.kdl"
# TRACE=1 records what tuiland sends to zellij, and zellij to kitanitty, with timestamps.
if [ "${TRACE:-0}" = 1 ]; then
    mv "$work/app.sh" "$work/app2.sh"
    printf '#!/bin/sh\nexec script -q -f -O "%s" -T "%s" -c "%s"\n' \
        "$out/inner.out" "$out/inner.time" "$work/app2.sh" > "$work/app.sh"
    chmod +x "$work/app.sh"
    KT_FLICKER_CMD="exec script -q -f -O $out/outer.out -T $out/outer.time -c '$KT_FLICKER_CMD'"
fi
export KT_FLICKER_DUMP=$out SDL_VIDEODRIVER="${SDL_VIDEODRIVER:-offscreen}"
cd "$root"
if [ -z "${KT_FLICKER_BIN:-}" ]; then
    KT_FLICKER_BIN=$(cargo test --release --no-run --message-format=json 2>/dev/null |
        sed -n 's/.*"name":"kitanitty".*"executable":"\([^"]*\)".*/\1/p' | tail -1)
fi
timeout 120 "$KT_FLICKER_BIN" flicker::flicker --ignored --nocapture --test-threads=1
