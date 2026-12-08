// Muster's glue for the offline Mermaid renderer (MermaidRenderer.swift).
// It runs only in the hidden, non-navigable web view, after the bundled
// mermaid.min.js, and turns one diagram source into a PNG data URL. The
// source arrives as a call argument, never as script text.
(function () {
  'use strict';
  let serial = 0;

  function naturalSize(svg) {
    const box = (svg.getAttribute('viewBox') || '').trim().split(/[\s,]+/).map(Number);
    if (box.length === 4 && box[2] > 0 && box[3] > 0) return { width: box[2], height: box[3] };
    const width = parseFloat(svg.getAttribute('width'));
    const height = parseFloat(svg.getAttribute('height'));
    if (width > 0 && height > 0) return { width, height };
    throw new Error('The diagram has no size');
  }

  function decode(image) {
    return image.decode ? image.decode() : new Promise((resolve, reject) => {
      image.onload = resolve;
      image.onerror = () => reject(new Error('The diagram image did not load'));
    });
  }

  // maxWidth: the widest the conversation shows it, in points; scale: the
  // screen's pixels per point; maxPixels: the canvas area limit.
  window.musterRenderMermaid = async function (source, dark, maxWidth, scale, maxPixels) {
    const fontFamily = '-apple-system, system-ui, "Helvetica Neue", sans-serif';
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: 'strict',
      theme: dark ? 'dark' : 'default',
      // SVG text instead of HTML labels: a foreignObject would taint the
      // canvas the diagram is drawn into.
      htmlLabels: false,
      flowchart: { htmlLabels: false },
      suppressErrorRendering: true,
      fontFamily,
      themeVariables: { fontFamily },
    });
    serial += 1;
    const id = 'muster-mermaid-' + serial;
    let svgText;
    try {
      svgText = (await mermaid.render(id, source)).svg;
    } finally {
      for (const leftover of [id, 'd' + id, 'i' + id]) document.getElementById(leftover)?.remove();
    }
    // Parsed as XML, not inserted into the page: nothing in it can run.
    const parsed = new DOMParser().parseFromString(svgText, 'image/svg+xml');
    const svg = parsed.documentElement;
    if (!svg || svg.localName !== 'svg' || parsed.getElementsByTagName('parsererror').length) {
      throw new Error('Mermaid did not produce an SVG document');
    }
    // With SVG labels Mermaid draws edge-label backgrounds at half opacity,
    // so the edge shows through its label like a strikethrough. Draw them
    // opaque, as Mermaid's HTML labels are; this rule comes after Mermaid's
    // own rule of the same specificity.
    const opaqueLabels = parsed.createElementNS('http://www.w3.org/2000/svg', 'style');
    opaqueLabels.textContent = '#' + id + ' .edgeLabel rect{opacity:1}';
    svg.appendChild(opaqueLabels);
    const { width, height } = naturalSize(svg);
    svg.setAttribute('width', String(width));
    svg.setAttribute('height', String(height));
    svg.style.maxWidth = 'none';

    const image = new Image();
    image.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(new XMLSerializer().serializeToString(svg));
    await decode(image);

    let pixels = scale * Math.min(1, maxWidth / width);
    const area = width * height * pixels * pixels;
    if (area > maxPixels) pixels *= Math.sqrt(maxPixels / area);
    pixels = Math.min(pixels, 8192 / width, 8192 / height);
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(width * pixels));
    canvas.height = Math.max(1, Math.round(height * pixels));
    canvas.getContext('2d').drawImage(image, 0, 0, canvas.width, canvas.height);
    // Throws a SecurityError if anything tainted the canvas.
    return { png: canvas.toDataURL('image/png'), width, height };
  };
})();
