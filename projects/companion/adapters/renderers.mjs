// Built-in default renderers for `vrm-3d` and `video-worker` character packs.
// Can be overridden by an operator-supplied `--renderer-plugin` registering before boot.

export function parseGlbVrmMeta(buffer) {
  const fallback = { valid: false, version: null, title: null, author: null, expressions: 0, meshes: 0 };
  if (!(buffer instanceof ArrayBuffer) || buffer.byteLength < 12) return fallback;
  const view = new DataView(buffer);
  const magic = view.getUint32(0, true);
  if (magic !== 0x46546c67) return fallback; // "glTF"
  const version = view.getUint32(4, true);
  const totalLen = view.getUint32(8, true);
  if (version !== 2 || totalLen > buffer.byteLength || buffer.byteLength < 20) return fallback;

  const chunkLen = view.getUint32(12, true);
  const chunkType = view.getUint32(16, true);
  if (chunkType !== 0x4e4f534a || 20 + chunkLen > buffer.byteLength || chunkLen > 4 << 20) {
    return { valid: true, version: 'glTF-2', title: null, author: null, expressions: 0, meshes: 0 };
  }
  let gltf;
  try {
    const jsonText = new TextDecoder().decode(new Uint8Array(buffer, 20, chunkLen));
    gltf = JSON.parse(jsonText);
  } catch {
    return { valid: true, version: 'glTF-2', title: null, author: null, expressions: 0, meshes: 0 };
  }
  const meshes = Array.isArray(gltf.meshes) ? gltf.meshes.length : 0;
  const vrm1 = gltf.extensions?.VRMC_vrm;
  if (vrm1 && typeof vrm1 === 'object') {
    const meta = vrm1.meta || {};
    const authors = Array.isArray(meta.authors) ? meta.authors.join(', ') : null;
    const exprs = vrm1.expressions?.preset ? Object.keys(vrm1.expressions.preset).length : 0;
    return { valid: true, version: 'VRM 1.0', title: meta.name || null, author: authors, expressions: exprs, meshes };
  }
  const vrm0 = gltf.extensions?.VRM;
  if (vrm0 && typeof vrm0 === 'object') {
    const meta = vrm0.meta || {};
    const exprs = Array.isArray(vrm0.blendShapeMaster?.blendShapeGroups) ? vrm0.blendShapeMaster.blendShapeGroups.length : 0;
    return { valid: true, version: 'VRM 0.x', title: meta.title || null, author: meta.author || null, expressions: exprs, meshes };
  }
  return { valid: true, version: 'glTF 2.0', title: gltf.asset?.generator || null, author: null, expressions: 0, meshes };
}

function prefersReducedMotion() {
  return Boolean(typeof window !== 'undefined' && window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches);
}

async function decodeImageBuffer(buf) {
  const blob = new Blob([buf]);
  if (typeof createImageBitmap === 'function') {
    try {
      return await createImageBitmap(blob);
    } catch {
      /* fallback for SVGs or codecs unsupported by createImageBitmap */
    }
  }
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(blob);
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(url);
      resolve(img);
    };
    img.onerror = (err) => {
      URL.revokeObjectURL(url);
      reject(err);
    };
    img.src = url;
  });
}

function drawVrmCanvas(ctx, w, h, snap, meta, blinkActive, reducedMotion = false) {
  ctx.clearRect(0, 0, w, h);
  const phase = snap.phase || 'idle';
  const expr = snap.expression || 'neutral';
  const mouth = Math.max(0, Math.min(1, snap.mouth || 0));
  const held = phase === 'held';
  const speaking = phase === 'speaking' && mouth > 0.01;

  // Soft 3D stage radial background
  const bg = ctx.createRadialGradient(w * 0.5, h * 0.35, 18, w * 0.5, h * 0.5, w * 0.68);
  bg.addColorStop(0, held ? '#3b2429' : '#263859');
  bg.addColorStop(1, '#121824');
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, w, h);

  // Perspective floor ring reacting to speaking energy
  const ringAlpha = held ? 0.25 : speaking ? 0.72 : 0.38;
  ctx.strokeStyle = held ? `rgba(248,113,113,${ringAlpha})` : `rgba(91,142,244,${ringAlpha})`;
  ctx.lineWidth = 2.5;
  ctx.beginPath();
  ctx.ellipse(w * 0.5, h * 0.87, 74 + mouth * 12, 16 + mouth * 4, 0, 0, Math.PI * 2);
  ctx.stroke();

  const bob = (held || reducedMotion) ? 0 : Math.sin(performance.now() * 0.0028) * (speaking ? 4 : 2);
  const cx = w * 0.5;
  const cy = h * 0.48 + bob;

  // Back hair & shoulders
  ctx.fillStyle = '#25314d';
  ctx.beginPath();
  ctx.ellipse(cx, cy + 72, 62, 42, 0, Math.PI, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = held ? '#4b5563' : '#2f6fed';
  ctx.beginPath();
  ctx.moveTo(cx - 56, h);
  ctx.quadraticCurveTo(cx - 50, cy + 56, cx, cy + 56);
  ctx.quadraticCurveTo(cx + 50, cy + 56, cx + 56, h);
  ctx.closePath();
  ctx.fill();

  // Head shading (2.5D sphere gradient)
  const faceGrad = ctx.createRadialGradient(cx - 14, cy - 22, 10, cx, cy, 56);
  faceGrad.addColorStop(0, '#fff0e4');
  faceGrad.addColorStop(1, '#ecc8b0');
  ctx.fillStyle = faceGrad;
  ctx.beginPath();
  ctx.ellipse(cx, cy, 46, 52, 0, 0, Math.PI * 2);
  ctx.fill();

  // Front hair silhouette
  ctx.fillStyle = '#1e273d';
  ctx.beginPath();
  ctx.arc(cx, cy - 12, 49, Math.PI * 0.96, Math.PI * 2.04);
  ctx.quadraticCurveTo(cx + 22, cy - 26, cx, cy - 16);
  ctx.quadraticCurveTo(cx - 22, cy - 28, cx - 49, cy - 6);
  ctx.fill();

  // Eyes + expression
  ctx.strokeStyle = '#181c25';
  ctx.fillStyle = '#181c25';
  ctx.lineWidth = 3.2;
  ctx.lineCap = 'round';
  for (const dir of [-1, 1]) {
    const ex = cx + dir * 18;
    const ey = cy - 4;
    if (blinkActive || expr === 'joy') {
      ctx.beginPath();
      ctx.arc(ex, ey + 2, 7, Math.PI * 1.1, Math.PI * 1.9);
      ctx.stroke();
    } else if (expr === 'thinking' && dir === 1) {
      ctx.beginPath();
      ctx.moveTo(ex - 7, ey);
      ctx.lineTo(ex + 7, ey);
      ctx.stroke();
    } else {
      ctx.beginPath();
      ctx.ellipse(ex, ey, 6, 7.5, 0, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#ffffff';
      ctx.beginPath();
      ctx.arc(ex + 2, ey - 2.5, 2.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#181c25';
    }
  }

  // Mouth driven smoothly by snap.mouth
  if (speaking) {
    const openH = 3 + mouth * 13;
    ctx.fillStyle = '#6b1d28';
    ctx.beginPath();
    ctx.ellipse(cx, cy + 25, 11, openH, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#e06c75';
    ctx.beginPath();
    ctx.ellipse(cx, cy + 25 + openH * 0.35, 6.5, Math.max(1.5, openH * 0.45), 0, 0, Math.PI * 2);
    ctx.fill();
  } else {
    ctx.strokeStyle = '#7a3b3e';
    ctx.lineWidth = 2.8;
    ctx.beginPath();
    if (expr === 'alert' || held) {
      ctx.arc(cx, cy + 30, 8, Math.PI * 1.15, Math.PI * 1.85);
    } else {
      ctx.arc(cx, cy + 22, 9, Math.PI * 0.15, Math.PI * 0.85);
    }
    ctx.stroke();
  }

  // VRM inspection badge at top
  const label = meta?.valid
    ? `${meta.version}${meta.title ? ` · ${meta.title}` : ''}`
    : 'VRM 3D';
  ctx.fillStyle = 'rgba(15, 23, 42, 0.72)';
  ctx.fillRect(10, 10, Math.min(w - 20, label.length * 7 + 16), 20);
  ctx.fillStyle = '#cbd5e1';
  ctx.font = '600 10px -apple-system, sans-serif';
  ctx.fillText(label.slice(0, 32), 18, 24);
}

export function registerBuiltinRenderers(registry) {
  if (!registry || typeof registry.register !== 'function') return;

  if (!registry.has?.('vrm-3d')) {
    registry.register('vrm-3d', {
      mount(host, ctx) {
        const canvas = document.createElement('canvas');
        canvas.className = 'renderer-canvas';
        canvas.width = 464;
        canvas.height = 464;
        host.replaceChildren(canvas);
        this._ctx = canvas.getContext('2d');
        this._meta = null;
        this._token = (this._token || 0) + 1;
        const token = this._token;
        this._lastSnap = { phase: 'idle', expression: 'neutral', mouth: 0 };
        ctx.fetchAsset('model')
          .then((buf) => {
            if (this._token !== token) return;
            this._meta = parseGlbVrmMeta(buf);
          })
          .catch(() => {
            if (this._token === token) this._meta = { valid: false };
          });
      },
      update(snap) {
        if (!this._ctx) return;
        this._lastSnap = snap || this._lastSnap;
        const reduced = prefersReducedMotion();
        const cycle = performance.now() % 4800;
        const blink = !reduced && cycle > 4620 && this._lastSnap.phase !== 'held';
        drawVrmCanvas(this._ctx, 464, 464, this._lastSnap, this._meta, blink, reduced);
      },
      unmount() {
        this._token = (this._token || 0) + 1;
        this._ctx = null;
        this._meta = null;
      },
    });
  }

  if (!registry.has?.('video-worker')) {
    registry.register('video-worker', {
      mount(host, ctx) {
        const canvas = document.createElement('canvas');
        canvas.className = 'renderer-canvas';
        canvas.width = 464;
        canvas.height = 464;
        host.replaceChildren(canvas);
        this._ctx = canvas.getContext('2d');
        this._anchor = ctx.info?.mouth_anchor || { x: 0.5, y: 0.65, width: 0.2 };
        this._img = null;
        this._token = (this._token || 0) + 1;
        const token = this._token;
        const key = (ctx.info?.asset_keys || []).includes('reference') ? 'reference' : 'neutral';
        ctx.fetchAsset(key)
          .then((buf) => decodeImageBuffer(buf))
          .then((bmp) => {
            if (this._token !== token) {
              if (bmp && typeof bmp.close === 'function') bmp.close();
              return;
            }
            this._img = bmp;
          })
          .catch(() => {
            if (this._token === token) this._img = null;
          });
      },
      update(snap) {
        const c = this._ctx;
        if (!c) return;
        const w = 464;
        const h = 464;
        c.clearRect(0, 0, w, h);
        const held = snap?.phase === 'held';
        const reduced = prefersReducedMotion();
        const mouth = Math.max(0, Math.min(1, snap?.mouth || 0));
        const bob = (held || reduced) ? 0 : Math.sin(performance.now() * 0.003) * (snap?.phase === 'speaking' ? 3 : 1.5);

        c.save();
        if (held) c.filter = 'grayscale(0.75) brightness(0.85)';
        if (this._img) {
          const iw = this._img.naturalWidth || this._img.width || w;
          const ih = this._img.naturalHeight || this._img.height || h;
          const scale = Math.max(w / iw, h / ih);
          const dw = iw * scale;
          const dh = ih * scale;
          c.drawImage(this._img, (w - dw) * 0.5, (h - dh) * 0.5 + bob, dw, dh);
        } else {
          c.fillStyle = '#1f2937';
          c.fillRect(0, 0, w, h);
        }
        c.restore();

        if (!held && snap?.phase === 'speaking' && mouth > 0.01) {
          const mx = this._anchor.x * w;
          const my = this._anchor.y * h + bob;
          const mw = Math.max(18, this._anchor.width * w * 0.42);
          const mh = 4 + mouth * mw * 0.45;
          c.fillStyle = 'rgba(72, 16, 24, 0.88)';
          c.beginPath();
          c.ellipse(mx, my, mw, mh, 0, 0, Math.PI * 2);
          c.fill();
          c.fillStyle = 'rgba(220, 108, 120, 0.85)';
          c.beginPath();
          c.ellipse(mx, my + mh * 0.35, mw * 0.55, mh * 0.4, 0, 0, Math.PI * 2);
          c.fill();
        }
      },
      unmount() {
        this._token = (this._token || 0) + 1;
        if (this._img && typeof this._img.close === 'function') {
          this._img.close();
        }
        this._img = null;
        this._ctx = null;
      },
    });
  }
}
