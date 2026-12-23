// Runs inside the page. Gives back its words and the controls that can be used, each with a number.
(() => {
  const shown = (node) => {
    const box = node.getBoundingClientRect();
    const style = getComputedStyle(node);
    return box.width > 0 && box.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
  };
  const secret = (node) =>
    node.type === 'password' || /cc-|one-time-code|password/.test(node.getAttribute('autocomplete') || '');
  const name = (node) =>
    (node.getAttribute('aria-label') || node.labels?.[0]?.innerText || node.innerText || node.placeholder || node.title || node.name || '')
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, 80);
  const controls = [];
  for (const old of document.querySelectorAll('[data-kepler]')) old.removeAttribute('data-kepler');
  for (const node of document.querySelectorAll('a[href],button,input,select,textarea,[role=button],[role=link],[role=tab],[role=menuitem],[contenteditable=true]')) {
    if (controls.length === 150) break;
    if (node.disabled || node.type === 'hidden' || !shown(node)) continue;
    node.setAttribute('data-kepler', String(controls.length + 1));
    controls.push({
      number: controls.length + 1,
      kind: node.getAttribute('role') || node.tagName.toLowerCase(),
      name: name(node),
      secret: secret(node),
    });
  }
  const words = (document.body?.innerText || '').replace(/\n{3,}/g, '\n\n');
  return { url: location.href, title: document.title.slice(0, 200), text: words.slice(0, 12000), cut: words.length > 12000, controls };
})()
