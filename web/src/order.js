// Use the same rip order operation for drag-and-drop and the keyboard/touch buttons.
let dragRow = null;

export function orderRow(content, name, index, count, move) {
  const row = document.createElement('div');
  row.className = 'orderRow';
  row.dataset.index = index;
  row.dataset.name = name;
  row.append(content);
  if (count < 2) return row;

  const handle = document.createElement('span');
  handle.textContent = '⠿';
  handle.className = 'grip';
  handle.title = `Drag ${name} to reorder`;
  handle.setAttribute('aria-hidden', 'true');
  row.prepend(handle);
  row.draggable = true;
  row.ondragstart = event => {
    if (row.closest('fieldset:disabled, [aria-busy=true]')) {
      event.preventDefault();
      return;
    }
    dragRow = row;
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', name);
    row.classList.add('moving');
  };
  function clear() {
    row.classList.remove('above', 'below');
  }
  function canDrop() {
    return dragRow && dragRow !== row && dragRow.parentElement === row.parentElement;
  }
  row.ondragover = event => {
    if (!canDrop()) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    row.classList.add(+dragRow.dataset.index < index ? 'below' : 'above');
  };
  row.ondragleave = clear;
  row.ondrop = event => {
    if (!canDrop()) return;
    event.preventDefault();
    const from = +dragRow.dataset.index;
    dragRow.ondragend();
    move(from, index);
  };
  row.ondragend = () => {
    row.classList.remove('moving');
    row.parentElement?.querySelectorAll('.above,.below').forEach(el => el.classList.remove('above','below'));
    dragRow = null;
  };

  for (const delta of [-1, 1]) {
    const button = document.createElement('button');
    const direction = delta < 0 ? 'up' : 'down';
    button.type = 'button';
    button.textContent = delta < 0 ? '↑' : '↓';
    button.className = `move ${direction}`;
    button.title = `Move ${name} ${direction}`;
    button.setAttribute('aria-label', button.title);
    button.disabled = index + delta < 0 || index + delta >= count;
    button.onclick = () => move(index, index + delta, direction);
    row.append(button);
  }
  return row;
}

export function restoreMoveFocus(container, name, direction) {
  if (!direction) return;
  const row = Array.from(container.children).find(el => el.dataset.name === name);
  const button = row?.querySelector(`.${direction}:enabled`) || row?.querySelector('.move:enabled');
  button?.focus({preventScroll:true});
  if (button) row.scrollIntoView({block:'nearest'});
}
