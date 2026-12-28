// SPDX-License-Identifier: Apache-2.0
// The structural checks of D-F13-49 (spec F13, A-F13-29): what a page drawn into a test document
// can be held to without a browser — one `h1` and headings in order, landmarks, every control named
// and labelled, no positive `tabindex`, and the live regions polite. Each check answers with what
// broke it, so a failing test says where.

/** The name a control is announced by: its label, its text, or its `aria-label`. */
function nameOf(element: Element, root: ParentNode): string {
  const labelled = element.getAttribute('aria-labelledby');
  if (labelled !== null) return labelled.split(' ').map((id) => root.querySelector(`#${id}`)?.textContent ?? '').join(' ').trim();
  const label = element.getAttribute('aria-label');
  if (label !== null) return label.trim();
  if (element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement) {
    const wrapping = element.closest('label');
    const pointing = element.id === '' ? null : root.querySelector(`label[for="${element.id}"]`);
    return (wrapping?.textContent ?? pointing?.textContent ?? '').trim();
  }
  return (element.textContent ?? '').trim();
}

/**
 * Every way the page breaks D-F13-49's structural rules, as sentences. None: it keeps them. A card
 * drawn alone (`whole: false`) is held to every rule but the page's own outline and landmarks.
 */
export function structuralProblems(root: HTMLElement, whole = true): string[] {
  const problems: string[] = [];
  const all = <T extends Element>(selector: string): T[] => [...root.querySelectorAll<T>(selector)];

  const h1 = all('h1').length;
  if (whole && h1 !== 1) problems.push(`${String(h1)} h1 elements, not one`);
  // Headings in order: none more than one level deeper than the one before it. A dialog starts
  // its own outline.
  const outline = all('h1, h2, h3, h4, h5, h6').filter((heading) => heading.closest('dialog') === null);
  let previous = 0;
  for (const heading of outline) {
    const level = Number(heading.tagName.slice(1));
    if (previous !== 0 && level - previous > 1) problems.push(`a heading jumps from h${String(previous)} to h${String(level)}: ${heading.textContent?.trim() ?? ''}`);
    previous = level;
  }
  if (whole) {
    for (const landmark of ['header', 'nav', 'main', 'footer']) {
      if (all(landmark).length === 0) problems.push(`no ${landmark}`);
    }
    if (all('nav').some((nav) => nav.getAttribute('aria-label') === null)) problems.push('a nav without a name');
    if (all('main').length !== 1) problems.push('not exactly one main');
  }

  for (const control of all('button, input, select, textarea, summary, a[href]')) {
    if (nameOf(control, root) === '') problems.push(`a control with no name: ${control.outerHTML.slice(0, 80)}`);
  }
  for (const field of all<HTMLInputElement>('input, select, textarea')) {
    if (field.type === 'hidden') continue;
    const labelled = field.closest('label') !== null || (field.id !== '' && root.querySelector(`label[for="${field.id}"]`) !== null);
    if (!labelled) problems.push(`a field with no label: ${field.outerHTML.slice(0, 80)}`);
  }
  // A group of choices is a fieldset with a legend.
  for (const group of all('input[type="radio"]')) {
    const fieldset = group.closest('fieldset');
    if (fieldset === null || fieldset.querySelector('legend') === null) problems.push(`a radio button outside a fieldset with a legend: ${group.getAttribute('name') ?? ''}`);
  }
  for (const element of all('[tabindex]')) {
    if (Number(element.getAttribute('tabindex')) > 0) problems.push(`a positive tabindex: ${element.outerHTML.slice(0, 80)}`);
  }
  for (const region of all('[aria-live]')) {
    if (region.getAttribute('aria-live') !== 'polite') problems.push(`a live region that is not polite: ${region.outerHTML.slice(0, 80)}`);
  }
  for (const dialog of all('dialog')) {
    const labelled = dialog.getAttribute('aria-labelledby');
    if (labelled === null || root.querySelector(`#${labelled}`) === null) problems.push('a dialog that its heading does not name');
  }
  return problems;
}
