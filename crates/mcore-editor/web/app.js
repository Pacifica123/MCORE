'use strict';

const state = { project: null, trackId: null, eventId: null, busy: false };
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
    const body = await request('/api/project');
    accept(body.project);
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

function accept(project) {
  state.project = project;
  if (!project.tracks.some(track => track.id === state.trackId)) {
    state.trackId = project.tracks[0]?.id || null;
  }
  if (!currentTrack()?.notes.some(note => note.id === state.eventId)) state.eventId = null;
  render();
}

function currentTrack() {
  return state.project?.tracks.find(track => track.id === state.trackId) || null;
}

function currentEvent() {
  return currentTrack()?.notes.find(note => note.id === state.eventId) || null;
}

function render() {
  const project = state.project;
  byId('project-title').textContent = project.title;
  byId('track-count').textContent = `${project.tracks.length}`;
  byId('undo').disabled = !project.can_undo;
  byId('redo').disabled = !project.can_redo;
  byId('save').disabled = !project.dirty;
  status(project.dirty ? 'Unsaved changes' : 'Saved', project.dirty);
  renderTracks();
  renderBuses();
  renderArrangement();
  renderPattern();
  renderInspector();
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
    button.addEventListener('click', () => { state.trackId = track.id; state.eventId = null; render(); });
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
      send('set_bus_gain', { bus_id: bus.id, numerator: Number(event.target.value), denominator: 1000 });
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
    button.addEventListener('click', () => { state.eventId = note.id; renderPattern(); renderInspector(); });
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
byId('materialize').addEventListener('click', async () => {
  const track = currentTrack();
  if (!track) return;
  const result = await send('materialize_track', { track_id: track.id });
  if (result?.created_track_id) { state.trackId = result.created_track_id; state.eventId = null; render(); }
});
byId('apply-degree').addEventListener('click', () => {
  const event = currentEvent();
  if (event?.editable) send('set_event_degree', { event_id: event.id, degree: Number(byId('degree').value) });
});
byId('delete-event').addEventListener('click', () => {
  const event = currentEvent();
  if (event?.editable) send('delete_event', { event_id: event.id });
});

load();
