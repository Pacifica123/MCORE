'use strict';

const PARAMETERS = ['time', 'degree', 'duration', 'velocity', 'pan'];
const state = {
  project: null,
  view3d: null,
  view: 'pattern',
  trackId: null,
  eventId: null,
  busy: false,
  projected: [],
  drag3d: null,
  ranges3d: null,
  extent3d: 1,
};
const byId = id => document.getElementById(id);

async function request(path, options = {}) {
  const response = await fetch(path, {
    headers: { 'Content-Type': 'application/json' },
    ...options,
  });
  const body = await response.json();
  if (!response.ok || !body.ok) throw new Error(body.error || `HTTP ${response.status}`);
  return body;
}

async function load() {
  try {
    const [projectBody, viewBody] = await Promise.all([
      request('/api/project'),
      request('/api/view3d'),
    ]);
    state.view3d = viewBody.view3d;
    accept(projectBody.project);
  } catch (error) {
    status(error.message, true);
  }
}

async function send(type, fields = {}) {
  if (state.busy || !state.project) return null;
  state.busy = true;
  status('Applying');
  try {
    const body = await request('/api/command', {
      method: 'POST',
      body: JSON.stringify({ revision: state.project.revision, type, ...fields }),
    });
    accept(body.project);
    status(body.project.dirty ? 'Unsaved changes' : 'Saved', body.project.dirty);
    return body.result;
  } catch (error) {
    status(error.message, true);
    if (error.message.includes('revision conflict')) await load();
    return null;
  } finally {
    state.busy = false;
  }
}

async function setViewMapping(property, parameter) {
  try {
    byId('view3d-save-state').textContent = 'mapping: saving';
    const body = await request('/api/view3d', {
      method: 'POST',
      body: JSON.stringify({ property, parameter }),
    });
    state.view3d = body.view3d;
    byId('view3d-save-state').textContent = 'mapping: saved in view3d.mcore';
    render3d();
  } catch (error) {
    byId('view3d-save-state').textContent = `mapping error: ${error.message}`;
  }
}

function accept(project) {
  state.project = project;
  if (!project.tracks.some(track => track.id === state.trackId)) {
    state.trackId = project.tracks[0]?.id || null;
  }
  if (!findEvent(state.eventId)) state.eventId = null;
  render();
}

function currentTrack() {
  return state.project?.tracks.find(track => track.id === state.trackId) || null;
}

function findEvent(eventId) {
  if (!eventId || !state.project) return null;
  for (const track of state.project.tracks) {
    const note = track.notes.find(item => item.id === eventId);
    if (note) return { track, note };
  }
  return null;
}

function currentEvent() {
  return findEvent(state.eventId)?.note || null;
}

function render() {
  const project = state.project;
  byId('project-title').textContent = project.title;
  byId('track-count').textContent = `${project.tracks.length}`;
  byId('undo').disabled = !project.can_undo;
  byId('redo').disabled = !project.can_redo;
  byId('save').disabled = !project.dirty;
  status(project.dirty ? 'Unsaved changes' : 'Saved', project.dirty);
  renderTabs();
  renderTracks();
  renderBuses();
  renderArrangement();
  renderPattern();
  renderInspector();
  render3dMapping();
  render3dInspector();
  requestAnimationFrame(render3d);
}

function renderTabs() {
  const pattern = state.view === 'pattern';
  byId('tab-pattern').classList.toggle('active', pattern);
  byId('tab-3d').classList.toggle('active', !pattern);
  byId('pattern-view').classList.toggle('hidden', !pattern);
  byId('view3d').classList.toggle('hidden', pattern);
}

function renderArrangement() {
  const graph = state.project.arrangement;
  const section = byId('arrangement-section');
  if (!graph) {
    section.classList.add('hidden');
    byId('arrangement').replaceChildren();
    return;
  }
  section.classList.remove('hidden');
  byId('arrangement-route').textContent = `default · ${graph.default_route}`;
  const outgoing = source => graph.transitions.filter(edge => edge.source_section_id === source);
  byId('arrangement').replaceChildren(...graph.sections.map(node => {
    const item = document.createElement('div');
    item.className = `graph-node${node.id === graph.start_section_id ? ' start' : ''}`;
    const edges = outgoing(node.id).map(edge => {
      const condition = edge.route ? `when ${edge.route}` : edge.repeat ? `repeat ${edge.repeat}` : 'always';
      return `${condition} → ${edge.destination_section_id.replace(/^section:[^.]+\./, '')}`;
    });
    item.innerHTML = `<div class="bus-head"><strong>${escapeHtml(node.id.replace(/^section:[^.]+\./, ''))}</strong><span class="badge">${node.duration.numerator}/${node.duration.denominator} beat</span></div><div class="graph-tracks">${node.track_ids.map(id => escapeHtml(id.replace(/^track:/, ''))).join(', ')}</div>${edges.map(edge => `<div class="graph-edge">${escapeHtml(edge)}</div>`).join('')}`;
    return item;
  }));
}

function renderTracks() {
  const root = byId('tracks');
  root.replaceChildren(...state.project.tracks.map(track => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `track-button${track.id === state.trackId ? ' active' : ''}`;
    const materialized = track.notes.filter(note => note.editable).length;
    button.innerHTML = `<span>${escapeHtml(track.name)}</span><span class="badge">${track.notes.length}${materialized ? ` / ${materialized} edit` : ''}</span>`;
    button.addEventListener('click', () => {
      state.trackId = track.id;
      state.eventId = null;
      render();
    });
    return button;
  }));
}

function renderBuses() {
  const root = byId('buses');
  root.replaceChildren(...state.project.buses.map(bus => {
    const item = document.createElement('div');
    item.className = 'bus';
    const value = Math.round(bus.gain.decimal * 1000);
    item.innerHTML = `<div class="bus-head"><strong>${escapeHtml(bus.name)}</strong><span class="badge">${escapeHtml(bus.kind)} · <b>${bus.gain.numerator}/${bus.gain.denominator}</b></span></div><input type="range" min="0" max="1000" value="${value}" aria-label="${escapeHtml(bus.name)} gain">`;
    item.querySelector('input').addEventListener('change', event => {
      send('set_bus_gain', {
        bus_id: bus.id,
        numerator: Number(event.target.value),
        denominator: 1000,
      });
    });
    return item;
  }));
}

function renderPattern() {
  const track = currentTrack();
  const pattern = byId('pattern');
  const empty = byId('empty');
  byId('track-title').textContent = track ? `${track.name} · ${track.instrument_id}` : 'Select a track';
  byId('materialize').disabled = !track || track.notes.length === 0;
  if (!track || track.notes.length === 0) {
    pattern.replaceChildren();
    empty.textContent = track ? 'This track has no note events.' : 'Select a track.';
    empty.classList.remove('hidden');
    return;
  }
  empty.classList.add('hidden');
  const notes = track.notes.filter(note => note.degree !== null);
  if (notes.length === 0) {
    pattern.replaceChildren();
    empty.textContent = 'This track has no degree-addressable notes.';
    empty.classList.remove('hidden');
    return;
  }
  const end = Math.max(1, ...notes.map(note => note.position.decimal + note.duration.decimal));
  const degrees = notes.map(note => note.degree);
  const minimum = Math.min(...degrees);
  const maximum = Math.max(...degrees);
  const rows = Math.max(1, maximum - minimum + 1);
  pattern.replaceChildren(...notes.map(note => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `note ${note.editable ? 'editable' : 'procedural'}${note.id === state.eventId ? ' selected' : ''}`;
    button.style.left = `${(note.position.decimal / end) * 100}%`;
    button.style.width = `${Math.max(.5, (note.duration.decimal / end) * 100)}%`;
    button.style.top = `${8 + ((maximum - note.degree) / rows) * 390}px`;
    button.textContent = `${note.degree}`;
    button.title = `${note.id}\n${note.position.numerator}/${note.position.denominator}`;
    button.addEventListener('click', () => {
      state.eventId = note.id;
      renderPattern();
      renderInspector();
      render3dInspector();
      render3d();
    });
    return button;
  }));
}

function renderInspector() {
  const event = currentEvent();
  const inspector = byId('inspector');
  if (!event) {
    inspector.classList.add('hidden');
    return;
  }
  inspector.classList.remove('hidden');
  byId('event-id').textContent = event.id;
  byId('event-origin').textContent = event.editable ? `from ${event.source_event_id}` : 'Procedural event. Materialize the track to edit it.';
  byId('degree').value = event.degree;
  byId('degree').disabled = !event.editable;
  byId('apply-degree').disabled = !event.editable;
  byId('delete-event').disabled = !event.editable;
}

function render3dMapping() {
  if (!state.view3d) return;
  for (const property of ['x', 'y', 'z', 'size', 'color']) {
    const select = byId(`map-${property}`);
    if (!select.options.length) {
      for (const parameter of PARAMETERS) {
        const option = document.createElement('option');
        option.value = parameter;
        option.textContent = parameter;
        select.append(option);
      }
    }
    select.value = state.view3d[property];
  }
}

function allDegreeNotes() {
  if (!state.project) return [];
  const result = [];
  for (const track of state.project.tracks) {
    for (const note of track.notes) {
      if (note.degree !== null) result.push({ track, note });
    }
  }
  return result;
}

function parameterValue(note, parameter) {
  switch (parameter) {
    case 'time': return note.position.decimal;
    case 'degree': return note.degree ?? 0;
    case 'duration': return note.duration.decimal;
    case 'velocity': return note.velocity.decimal;
    case 'pan': return note.pan.decimal;
    default: return 0;
  }
}

function normalize(value, minimum, maximum) {
  if (!Number.isFinite(value) || maximum <= minimum) return 0;
  return ((value - minimum) / (maximum - minimum)) * 2 - 1;
}

function render3d() {
  if (state.view !== '3d' || !state.view3d || !state.project) return;
  const canvas = byId('music-3d');
  const width = Math.max(1, Math.floor(canvas.clientWidth));
  const height = Math.max(1, Math.floor(canvas.clientHeight));
  const ratio = Math.max(1, window.devicePixelRatio || 1);
  const targetWidth = Math.floor(width * ratio);
  const targetHeight = Math.floor(height * ratio);
  if (canvas.width !== targetWidth || canvas.height !== targetHeight) {
    canvas.width = targetWidth;
    canvas.height = targetHeight;
  }
  const context = canvas.getContext('2d');
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.clearRect(0, 0, width, height);

  const entries = allDegreeNotes();
  const empty = byId('empty-3d');
  if (entries.length === 0) {
    empty.textContent = 'There are no degree-addressable notes to project.';
    empty.classList.remove('hidden');
    state.projected = [];
    return;
  }
  empty.classList.add('hidden');

  const properties = [state.view3d.x, state.view3d.y, state.view3d.z, state.view3d.size, state.view3d.color];
  const ranges = Object.fromEntries(PARAMETERS.map(parameter => {
    const values = entries.map(({ note }) => parameterValue(note, parameter));
    return [parameter, [Math.min(...values), Math.max(...values)]];
  }));
  state.ranges3d = ranges;
  const normalized = (note, parameter) => {
    const [minimum, maximum] = ranges[parameter];
    return normalize(parameterValue(note, parameter), minimum, maximum);
  };

  const yaw = Number(byId('camera-yaw').value) * Math.PI / 180;
  const pitch = Number(byId('camera-pitch').value) * Math.PI / 180;
  const cosYaw = Math.cos(yaw);
  const sinYaw = Math.sin(yaw);
  const cosPitch = Math.cos(pitch);
  const sinPitch = Math.sin(pitch);
  const extent = Math.min(width, height) * .31;
  state.extent3d = extent;

  const project = (x, y, z) => {
    const x1 = x * cosYaw - z * sinYaw;
    const z1 = x * sinYaw + z * cosYaw;
    const y1 = y * cosPitch - z1 * sinPitch;
    const z2 = y * sinPitch + z1 * cosPitch;
    const perspective = 1 / Math.max(.8, 2.8 - z2 * .55);
    return {
      x: width * .5 + x1 * extent * perspective * 2.2,
      y: height * .5 - y1 * extent * perspective * 2.2,
      z: z2,
    };
  };

  draw3dAxes(context, project, width, height, state.view3d);

  const points = entries.map(({ track, note }) => {
    const x = normalized(note, state.view3d.x);
    const y = normalized(note, state.view3d.y);
    const z = normalized(note, state.view3d.z);
    const sizeValue = (normalized(note, state.view3d.size) + 1) * .5;
    const colorValue = (normalized(note, state.view3d.color) + 1) * .5;
    const screen = project(x, y, z);
    return {
      track,
      note,
      ...screen,
      radius: 4 + sizeValue * 10,
      hue: 185 + colorValue * 125,
    };
  }).sort((left, right) => left.z - right.z);

  state.projected = points;
  for (const point of points) {
    const selected = point.note.id === state.eventId;
    context.beginPath();
    context.arc(point.x, point.y, point.radius + (selected ? 3 : 0), 0, Math.PI * 2);
    context.fillStyle = point.note.editable
      ? `hsla(${point.hue}, 72%, 62%, .9)`
      : `hsla(${point.hue}, 16%, 62%, .55)`;
    context.fill();
    if (selected) {
      context.lineWidth = 2;
      context.strokeStyle = '#ffffff';
      context.stroke();
    }
  }

  context.fillStyle = 'rgba(236,239,244,.72)';
  context.font = '11px system-ui, sans-serif';
  context.fillText(`${points.length} notes · x=${properties[0]} · y=${properties[1]} · z=${properties[2]}`, 12, height - 14);
}

function draw3dAxes(context, project, width, height, mapping) {
  const axes = [
    { vector: [1.25, 0, 0], label: `X · ${mapping.x}` },
    { vector: [0, 1.25, 0], label: `Y · ${mapping.y}` },
    { vector: [0, 0, 1.25], label: `Z · ${mapping.z}` },
  ];
  const origin = project(-1.05, -1.05, -1.05);
  context.lineWidth = 1;
  context.strokeStyle = 'rgba(190,115,255,.45)';
  context.fillStyle = 'rgba(236,239,244,.62)';
  context.font = '10px system-ui, sans-serif';
  for (const axis of axes) {
    const end = project(-1.05 + axis.vector[0], -1.05 + axis.vector[1], -1.05 + axis.vector[2]);
    context.beginPath();
    context.moveTo(origin.x, origin.y);
    context.lineTo(end.x, end.y);
    context.stroke();
    context.fillText(axis.label, Math.min(width - 90, end.x + 5), Math.max(12, Math.min(height - 6, end.y)));
  }
}

function render3dInspector() {
  const event = currentEvent();
  const inspector = byId('inspector-3d');
  if (!event) {
    inspector.classList.add('hidden');
    return;
  }
  inspector.classList.remove('hidden');
  byId('event-3d-id').textContent = event.id;
  byId('event-3d-origin').textContent = event.editable ? `from ${event.source_event_id}` : 'Procedural point. Materialize its track before editing.';
  byId('event-time').value = rationalText(event.position);
  byId('event-degree-3d').value = event.degree;
  byId('event-duration').value = rationalText(event.duration);
  byId('event-velocity').value = rationalText(event.velocity);
  byId('event-pan').value = rationalText(event.pan);
  for (const id of ['event-time', 'event-degree-3d', 'event-duration', 'event-velocity', 'event-pan']) {
    byId(id).disabled = !event.editable;
  }
  byId('apply-3d-event').disabled = !event.editable;
  byId('delete-event-3d').disabled = !event.editable;
}

function rationalText(value) {
  if (value.denominator === 1) return String(value.numerator);
  return `${value.numerator}/${value.denominator}`;
}

function exactRational(raw) {
  const text = String(raw).trim();
  const fractionMatch = text.match(/^(-?\d+)\s*\/\s*(\d+)$/);
  if (fractionMatch) {
    const denominator = Number(fractionMatch[2]);
    if (denominator === 0) throw new Error('rational denominator cannot be zero');
    return reduceRational(Number(fractionMatch[1]), denominator);
  }
  if (!/^-?\d+(?:\.\d+)?$/.test(text)) {
    throw new Error(`invalid exact rational ${text}`);
  }
  const negative = text.startsWith('-');
  const body = negative ? text.slice(1) : text;
  const [integer, fraction = ''] = body.split('.');
  const denominator = 10 ** fraction.length;
  const numerator = Number(integer) * denominator + Number(fraction || 0);
  const signed = negative ? -numerator : numerator;
  return reduceRational(signed, denominator);
}

function reduceRational(numerator, denominator) {
  let a = Math.abs(numerator);
  let b = denominator;
  while (b !== 0) [a, b] = [b, a % b];
  const divisor = a || 1;
  return { numerator: numerator / divisor, denominator: denominator / divisor };
}

async function apply3dEvent() {
  const event = currentEvent();
  if (!event?.editable) return;
  try {
    const updates = [
      ['set_event_position', { event_id: event.id, ...exactRational(byId('event-time').value) }],
      ['set_event_degree', { event_id: event.id, degree: Number(byId('event-degree-3d').value) }],
      ['set_event_duration', { event_id: event.id, ...exactRational(byId('event-duration').value) }],
      ['set_event_velocity', { event_id: event.id, ...exactRational(byId('event-velocity').value) }],
      ['set_event_pan', { event_id: event.id, ...exactRational(byId('event-pan').value) }],
    ];
    for (const [type, fields] of updates) {
      const latest = currentEvent();
      if (!latest) break;
      await send(type, fields);
    }
  } catch (error) {
    status(error.message, true);
  }
}

function nearest3dPoint(event) {
  const canvas = byId('music-3d');
  const rect = canvas.getBoundingClientRect();
  const x = event.clientX - rect.left;
  const y = event.clientY - rect.top;
  let best = null;
  let distance = Infinity;
  for (const point of state.projected) {
    const candidate = Math.hypot(point.x - x, point.y - y);
    if (candidate <= Math.max(10, point.radius + 5) && candidate < distance) {
      best = point;
      distance = candidate;
    }
  }
  return best;
}

function select3dPoint(event) {
  const best = nearest3dPoint(event);
  if (!best) return;
  state.trackId = best.track.id;
  state.eventId = best.note.id;
  renderTracks();
  render3dInspector();
  renderInspector();
  render3d();
}

function begin3dDrag(event) {
  const point = nearest3dPoint(event);
  if (!point) return;
  state.trackId = point.track.id;
  state.eventId = point.note.id;
  if (!point.note.editable) {
    render();
    return;
  }
  state.drag3d = {
    pointerId: event.pointerId,
    point,
    startX: event.clientX,
    startY: event.clientY,
  };
  byId('music-3d').setPointerCapture(event.pointerId);
  renderTracks();
  render3dInspector();
  renderInspector();
  render3d();
}

function denormalize(normalized, minimum, maximum) {
  if (maximum <= minimum) return minimum;
  const unit = (Math.max(-1, Math.min(1, normalized)) + 1) * .5;
  return minimum + unit * (maximum - minimum);
}

function commandForMappedValue(eventId, parameter, value) {
  if (parameter === 'degree') {
    return ['set_event_degree', { event_id: eventId, degree: Math.round(value) }];
  }
  const exact = exactRational(String(Math.round(value * 10000) / 10000));
  const type = {
    time: 'set_event_position',
    duration: 'set_event_duration',
    velocity: 'set_event_velocity',
    pan: 'set_event_pan',
  }[parameter];
  return [type, { event_id: eventId, ...exact }];
}

async function finish3dDrag(event) {
  const drag = state.drag3d;
  if (!drag || drag.pointerId !== event.pointerId || !state.ranges3d || !state.view3d) return;
  state.drag3d = null;
  const scale = Math.max(80, state.extent3d * 1.5);
  const deltaX = (event.clientX - drag.startX) / scale;
  const deltaY = -(event.clientY - drag.startY) / scale;
  if (Math.hypot(deltaX, deltaY) < .015) return;

  const updates = new Map();
  for (const [parameter, delta] of [[state.view3d.x, deltaX], [state.view3d.y, deltaY]]) {
    const range = state.ranges3d[parameter];
    const original = normalize(parameterValue(drag.point.note, parameter), range[0], range[1]);
    updates.set(parameter, denormalize(original + delta, range[0], range[1]));
  }
  for (const [parameter, value] of updates) {
    const [type, fields] = commandForMappedValue(drag.point.note.id, parameter, value);
    await send(type, fields);
  }
}

function cancel3dDrag(event) {
  if (state.drag3d?.pointerId === event.pointerId) state.drag3d = null;
}

function status(message, dirty = false) {
  byId('status').textContent = message;
  byId('status').classList.toggle('dirty', dirty);
}

function escapeHtml(value) {
  return String(value).replace(/[&<>"]/g, char => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[char]);
}

byId('undo').addEventListener('click', () => send('undo'));
byId('redo').addEventListener('click', () => send('redo'));
byId('save').addEventListener('click', () => send('save'));
byId('tab-pattern').addEventListener('click', () => { state.view = 'pattern'; renderTabs(); });
byId('tab-3d').addEventListener('click', () => { state.view = '3d'; renderTabs(); requestAnimationFrame(render3d); });
byId('materialize').addEventListener('click', async () => {
  const track = currentTrack();
  if (!track) return;
  const result = await send('materialize_track', { track_id: track.id });
  if (result?.created_track_id) {
    state.trackId = result.created_track_id;
    state.eventId = null;
    render();
  }
});
byId('apply-degree').addEventListener('click', () => {
  const event = currentEvent();
  if (event?.editable) send('set_event_degree', { event_id: event.id, degree: Number(byId('degree').value) });
});
byId('delete-event').addEventListener('click', () => {
  const event = currentEvent();
  if (event?.editable) send('delete_event', { event_id: event.id });
});
byId('apply-3d-event').addEventListener('click', apply3dEvent);
byId('delete-event-3d').addEventListener('click', () => {
  const event = currentEvent();
  if (event?.editable) send('delete_event', { event_id: event.id });
});
for (const property of ['x', 'y', 'z', 'size', 'color']) {
  byId(`map-${property}`).addEventListener('change', event => setViewMapping(property, event.target.value));
}
byId('camera-yaw').addEventListener('input', render3d);
byId('camera-pitch').addEventListener('input', render3d);
byId('music-3d').addEventListener('click', select3dPoint);
byId('music-3d').addEventListener('pointerdown', begin3dDrag);
byId('music-3d').addEventListener('pointerup', finish3dDrag);
byId('music-3d').addEventListener('pointercancel', cancel3dDrag);
window.addEventListener('resize', () => requestAnimationFrame(render3d));

load();
