// Module — 组件：前置任务选择器（输入联想 + 层级视图点选）
(function() {
  'use strict';

  function tr(key, fallback, params) {
    const I18n = window.ModuleApp && window.ModuleApp.I18n;
    if (I18n && typeof I18n.t === 'function') {
      if (typeof I18n.hasKey !== 'function' || I18n.hasKey(key)) {
        return I18n.t(key, params);
      }
    }
    let text = fallback || key;
    if (params && typeof text === 'string') {
      text = text.replace(/\{(\w+)\}/g, (m, k) =>
        Object.prototype.hasOwnProperty.call(params, k) && params[k] !== undefined && params[k] !== null
          ? String(params[k])
          : m
      );
    }
    return text;
  }

  function getTasks() {
    return window.ModuleApp?.State?.state?.tasks || [];
  }

  /** 构建 id -> 层级路径（如 "父/子"），防御 parentId 环 */
  function buildPathMap(tasks) {
    const byId = new Map();
    for (const t of tasks) byId.set(t.id, t);
    const cache = new Map();
    function getPath(id) {
      if (cache.has(id)) return cache.get(id);
      const parts = [];
      const seen = new Set();
      let cur = byId.get(id);
      while (cur && !seen.has(cur.id)) {
        seen.add(cur.id);
        parts.unshift(String(cur.content || '').trim());
        cur = cur.parentId ? byId.get(cur.parentId) : null;
      }
      const p = parts.join(' / ');
      cache.set(id, p);
      return p;
    }
    for (const t of tasks) getPath(t.id);
    return cache;
  }

  /** 判断将 candidatePredId 设为 currentTaskId 的前置是否会成环或自引用 */
  function wouldCreateCycle(tasks, currentTaskId, candidatePredId) {
    if (!candidatePredId) return false;
    if (currentTaskId && candidatePredId === currentTaskId) return true;
    if (!currentTaskId) return false;
    const byId = new Map();
    for (const t of tasks) byId.set(t.id, t);
    const visited = new Set();
    const stack = [candidatePredId];
    while (stack.length > 0) {
      const id = stack.pop();
      if (id === currentTaskId) return true;
      if (visited.has(id)) continue;
      visited.add(id);
      const t = byId.get(id);
      const preds = Array.isArray(t?.predecessorIds) ? t.predecessorIds : [];
      for (const pid of preds) {
        if (pid === currentTaskId) return true;
        if (!visited.has(pid)) stack.push(pid);
      }
    }
    return false;
  }

  /** 评分匹配：0 精确，1 前缀，2 包含，null 不匹配 */
  function scoreTask(task, queryLower, pathLower) {
    const nameLower = String(task.content || '').trim().toLowerCase();
    if (!queryLower) return 2;
    if (nameLower === queryLower) return 0;
    if (nameLower.startsWith(queryLower)) return 1;
    if (nameLower.includes(queryLower) || pathLower.includes(queryLower)) return 2;
    return null;
  }

  /**
   * 获取按长度降序排列的唯一任务名（trim 后，去空）
   */
  function getUniqueNamesDesc(tasks) {
    const set = new Set();
    for (const t of tasks) {
      const name = String(t.content || '').trim();
      if (name) set.add(name);
    }
    return [...set].sort((a, b) => b.length - a.length);
  }

  /**
   * 解析输入文本为 { prefix, query }：前段为已匹配的任务名，末段为当前正在输入的查询词。
   * 支持任务名内部含空格。
   */
  function splitInputTail(rawText, tasks) {
    const raw = String(rawText || '');
    if (!raw.trim()) return { prefix: '', query: '' };
    if (/\s$/.test(raw)) return { prefix: raw.trim(), query: '' };

    const namesDesc = getUniqueNamesDesc(tasks);
    const trimmed = raw.trimStart();
    let pos = 0;
    const confirmed = [];

    while (pos < trimmed.length) {
      while (pos < trimmed.length && /\s/.test(trimmed[pos])) pos++;
      if (pos >= trimmed.length) break;
      const rest = trimmed.slice(pos);
      let matched = null;
      for (const name of namesDesc) {
        if (rest.length >= name.length && rest.slice(0, name.length).toLowerCase() === name.toLowerCase()) {
          const nextCh = rest[name.length];
          if (nextCh === undefined || /\s/.test(nextCh)) {
            matched = rest.slice(0, name.length);
            break;
          }
        }
      }
      if (matched) {
        // 如果已匹配到文本最末尾，视为仍在编辑该段（供下拉联想），不吞进 prefix
        if (pos + matched.length >= trimmed.length) {
          return { prefix: confirmed.join(' '), query: rest };
        }
        confirmed.push(matched);
        pos += matched.length;
      } else {
        return { prefix: confirmed.join(' '), query: rest };
      }
    }
    return { prefix: confirmed.join(' '), query: '' };
  }

  /**
   * 最长名贪心解析前置任务文本。
   * @returns {{ ids: string[] } | { error: string }}
   */
  function parsePredecessorText(rawText, tasks, pickedIdByName, currentTaskId) {
    const raw = String(rawText || '').trim();
    if (!raw) return { ids: [] };

    const byId = new Map();
    const byNameLower = new Map();
    for (const t of tasks) {
      byId.set(t.id, t);
      const key = String(t.content || '').trim().toLowerCase();
      if (!key) continue;
      if (!byNameLower.has(key)) byNameLower.set(key, []);
      byNameLower.get(key).push(t);
    }
    const namesDesc = [...byNameLower.keys()].sort((a, b) => b.length - a.length);

    // 拷贝队列，避免反复 resolve 破坏内部状态
    const queues = new Map();
    if (pickedIdByName) {
      for (const [k, arr] of pickedIdByName.entries()) {
        queues.set(k.toLowerCase(), Array.isArray(arr) ? [...arr] : []);
      }
    }

    const result = [];
    const seenIds = new Set();
    let pos = 0;

    while (pos < raw.length) {
      while (pos < raw.length && /\s/.test(raw[pos])) pos++;
      if (pos >= raw.length) break;

      const rest = raw.slice(pos);
      const restLower = rest.toLowerCase();
      let matchedKey = null;
      let matchedText = null;
      for (const key of namesDesc) {
        if (restLower.startsWith(key)) {
          const nextCh = rest[key.length];
          if (nextCh === undefined || /\s/.test(nextCh)) {
            matchedKey = key;
            matchedText = rest.slice(0, key.length);
            break;
          }
        }
      }

      if (!matchedKey) {
        const end = rest.search(/\s/);
        const badToken = end < 0 ? rest : rest.slice(0, end);
        return {
          error: tr('modal.predecessorsNotFound', `找不到前置任务：${badToken}`, { name: badToken })
        };
      }

      const candidates = byNameLower.get(matchedKey) || [];
      let chosen = null;
      const q = queues.get(matchedKey);
      if (q && q.length > 0) {
        while (q.length > 0) {
          const queuedId = q.shift();
          const found = byId.get(queuedId);
          if (found && String(found.content || '').trim().toLowerCase() === matchedKey) {
            chosen = found;
            break;
          }
        }
      }
      if (!chosen) {
        if (candidates.length === 1) {
          chosen = candidates[0];
        } else if (candidates.length > 1) {
          return {
            error: tr('modal.predecessorsAmbiguous', `存在多个同名任务“${matchedText}”，请从下拉列表选择`, { name: matchedText })
          };
        } else {
          return {
            error: tr('modal.predecessorsNotFound', `找不到前置任务：${matchedText}`, { name: matchedText })
          };
        }
      }

      if (currentTaskId && chosen.id === currentTaskId) {
        return { error: tr('modal.predecessorsSelf', '不能将任务自身设为前置任务') };
      }
      if (wouldCreateCycle(tasks, currentTaskId, chosen.id)) {
        return { error: tr('modal.predecessorsCycle', '所选前置任务会导致循环依赖') };
      }

      if (!seenIds.has(chosen.id)) {
        seenIds.add(chosen.id);
        result.push(chosen.id);
      }
      pos += matchedKey.length;
    }

    return { ids: result };
  }

  function isValidDateStr(v) {
    return typeof v === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(v);
  }

  function predecessorSetKey(ids) {
    if (!Array.isArray(ids) || ids.length === 0) return '';
    return [...new Set(ids)].sort().join('\0');
  }

  /** 有效截止：自身 + 活跃子孙最大值，否则继承最近祖先 */
  function getEffectiveDeadline(taskOrId, tasks) {
    const list = tasks || getTasks();
    if (!taskOrId || !Array.isArray(list) || list.length === 0) return null;
    const byId = new Map();
    const childrenByParent = new Map();
    for (const t of list) {
      if (!t || !t.id) continue;
      byId.set(t.id, t);
      if (t.parentId) {
        if (!childrenByParent.has(t.parentId)) childrenByParent.set(t.parentId, []);
        childrenByParent.get(t.parentId).push(t);
      }
    }
    const root = typeof taskOrId === 'string' ? byId.get(taskOrId) : taskOrId;
    if (!root || !root.id) return null;
    let max = isValidDateStr(root.deadline) ? root.deadline : null;
    const visited = new Set([root.id]);
    const stack = [...(childrenByParent.get(root.id) || [])];
    while (stack.length > 0) {
      const cur = stack.pop();
      if (!cur || !cur.id || visited.has(cur.id)) continue;
      visited.add(cur.id);
      if (!cur.completed && isValidDateStr(cur.deadline)) {
        if (!max || cur.deadline > max) max = cur.deadline;
      }
      const kids = childrenByParent.get(cur.id);
      if (kids) for (const k of kids) stack.push(k);
    }
    if (max) return max;
    const seenAnc = new Set([root.id]);
    let parentId = root.parentId;
    while (parentId && !seenAnc.has(parentId)) {
      seenAnc.add(parentId);
      const parent = byId.get(parentId);
      if (!parent) break;
      if (isValidDateStr(parent.deadline)) return parent.deadline;
      parentId = parent.parentId;
    }
    return null;
  }

  /** 计算一组前置任务中最晚的有效截止日期（YYYY-MM-DD） */
  function getMaxDeadline(ids, tasks) {
    const list = tasks || getTasks();
    if (!Array.isArray(ids) || ids.length === 0) return null;
    const idSet = new Set(ids);
    let max = null;
    for (const t of list) {
      if (!idSet.has(t.id)) continue;
      const dl = getEffectiveDeadline(t, list);
      if (dl && (!max || dl > max)) max = dl;
    }
    return max;
  }

  const PredecessorPicker = {
    _initialized: false,
    _input: null,
    _dropdown: null,
    _pickBtn: null,
    _pickBar: null,
    _pickCount: null,
    _pickConfirmBtn: null,
    _pickCancelBtn: null,

    _currentTaskId: null,
    _pickedIdByName: new Map(), // nameLower -> [id, ...]
    _initialPredKey: '',
    _lastSyncedPredKey: '',
    _manualStartDate: false,
    _dropdownItems: [],
    _activeIndex: -1,
    _dropdownOpen: false,

    _picking: false,
    _pickSelectedIds: new Set(),
    _captureClick: null,
    _captureDblClick: null,
    _captureDragStart: null,
    _captureKeydown: null,
    _boundReposition: null,

    // 暴露纯函数供逻辑层自测
    _helpers: {
      buildPathMap,
      wouldCreateCycle,
      scoreTask,
      splitInputTail,
      parsePredecessorText,
      predecessorSetKey,
      getEffectiveDeadline,
      getMaxDeadline,
    },

    init() {
      if (this._initialized) return;
      this._input = document.getElementById('taskPredecessors');
      this._dropdown = document.getElementById('predDropdown');
      this._pickBtn = document.getElementById('taskPredecessorsPickBtn');
      this._pickBar = document.getElementById('predPickBar');
      this._pickCount = document.getElementById('predPickCount');
      this._pickConfirmBtn = document.getElementById('predPickConfirmBtn');
      this._pickCancelBtn = document.getElementById('predPickCancelBtn');
      if (!this._input || !this._dropdown) return;
      this._initialized = true;

      this._boundReposition = () => {
        if (this._dropdownOpen) this._positionDropdown();
      };

      this._input.addEventListener('input', () => {
        this._refreshDropdown();
        this._syncStartDateForPredecessors();
      });

      this._input.addEventListener('focus', () => {
        this._refreshDropdown();
      });

      this._input.addEventListener('blur', () => {
        setTimeout(() => {
          if (document.activeElement !== this._input) {
            this.closeDropdown();
          }
        }, 150);
      });

      this._input.addEventListener('keydown', (e) => {
        if (e.isComposing) return;
        if (e.key === 'ArrowDown') {
          e.preventDefault();
          e.stopPropagation();
          if (!this._dropdownOpen) this._refreshDropdown();
          if (this._dropdownItems.length > 0) {
            this._activeIndex = (this._activeIndex + 1) % this._dropdownItems.length;
            this._updateActiveHighlight();
          }
          return;
        }
        if (e.key === 'ArrowUp') {
          e.preventDefault();
          e.stopPropagation();
          if (!this._dropdownOpen) this._refreshDropdown();
          if (this._dropdownItems.length > 0) {
            this._activeIndex = this._activeIndex <= 0
              ? this._dropdownItems.length - 1
              : this._activeIndex - 1;
            this._updateActiveHighlight();
          }
          return;
        }
        if (e.key === 'Enter') {
          e.preventDefault();
          e.stopPropagation();
          this._handleEnterKey();
          return;
        }
      });

      this._dropdown.addEventListener('mousedown', (e) => {
        // 阻止输入框失焦，确保点击下拉项能触发选择
        e.preventDefault();
        const item = e.target.closest('.pred-dropdown-item[data-id]');
        if (!item) return;
        const id = item.dataset.id;
        const task = getTasks().find(t => t.id === id);
        if (task) this._pickFromDropdown(task);
      });

      this._pickBtn?.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        this.startPickMode();
      });

      this._pickConfirmBtn?.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        this.exitPickMode(true);
      });

      this._pickCancelBtn?.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        this.exitPickMode(false);
      });

      window.addEventListener('resize', this._boundReposition);
      const modalBody = document.querySelector('#taskModal .modal-body');
      if (modalBody) modalBody.addEventListener('scroll', this._boundReposition, { passive: true });
    },

    open(taskData, currentTaskId) {
      if (!this._initialized) this.init();
      this._currentTaskId = currentTaskId || null;
      this._pickedIdByName = new Map();
      this.closeDropdown();

      const tasks = getTasks();
      const byId = new Map(tasks.map(t => [t.id, t]));
      const predIds = Array.isArray(taskData?.predecessorIds) ? taskData.predecessorIds : [];
      const validPredIds = [];
      const names = [];
      for (const id of predIds) {
        const t = byId.get(id);
        if (!t) continue;
        const name = String(t.content || '').trim();
        if (!name) continue;
        names.push(name);
        validPredIds.push(t.id);
        this._pushPickedId(name, t.id);
      }
      if (this._input) {
        this._setSelection(validPredIds, names);
      }
      const predKey = predecessorSetKey(validPredIds);
      this._initialPredKey = predKey;
      this._lastSyncedPredKey = predKey;
      const startEl = document.getElementById('taskStartDate');
      const currentStart = startEl ? String(startEl.value || '').trim() : '';
      if (validPredIds.length > 0 && !currentStart && startEl) {
        const maxDl = getMaxDeadline(validPredIds, tasks);
        if (maxDl) {
          startEl.value = maxDl;
          window.ModuleApp.Modal?.updateDateBtns?.();
        }
        this._manualStartDate = false;
      } else {
        this._manualStartDate = !!currentStart;
      }
    },

    _setSelection(ids, names) {
      this._input.value = names.join(' ');
      this._selection = { text: this._input.value, ids: [...ids] };
    },

    resolve() {
      if (!this._input) return { ids: [] };
      const tasks = getTasks();
      if (this._selection && this._selection.text === this._input.value) {
        // Display text is not an encoding: ["a","b"] and ["a b"] look identical.
        return { ids: [...this._selection.ids] };
      }
      return parsePredecessorText(this._input.value, tasks, this._pickedIdByName, this._currentTaskId);
    },

    getEffectiveDeadline(taskOrId) {
      return getEffectiveDeadline(taskOrId, getTasks());
    },

    getMaxDeadline(ids) {
      return getMaxDeadline(ids, getTasks());
    },

    markStartDateManual() {
      this._manualStartDate = true;
    },

    shouldSyncOnSave(predecessorIds, currentStartDate) {
      if (!Array.isArray(predecessorIds) || predecessorIds.length === 0) return false;
      if (!String(currentStartDate || '').trim()) return true;
      const nextKey = predecessorSetKey(predecessorIds);
      if (nextKey !== this._lastSyncedPredKey) return true;
      if (nextKey !== this._initialPredKey && !this._manualStartDate) return true;
      return false;
    },

    isDropdownOpen() {
      return this._dropdownOpen;
    },

    closeDropdown() {
      if (!this._dropdown) return;
      this._dropdown.hidden = true;
      this._dropdownOpen = false;
      this._activeIndex = -1;
      if (this._input) this._input.setAttribute('aria-expanded', 'false');
    },

    _pushPickedId(name, id) {
      const key = String(name || '').trim().toLowerCase();
      if (!key || !id) return;
      if (!this._pickedIdByName.has(key)) this._pickedIdByName.set(key, []);
      this._pickedIdByName.get(key).push(id);
    },

    _handleEnterKey() {
      const tasks = getTasks();
      if (this._dropdownOpen && this._activeIndex >= 0 && this._activeIndex < this._dropdownItems.length) {
        this._pickFromDropdown(this._dropdownItems[this._activeIndex].task);
        return;
      }
      const { query } = splitInputTail(this._input.value, tasks);
      const q = query.trim();
      if (!q) {
        this.closeDropdown();
        return;
      }
      const qLower = q.toLowerCase();
      const exactMatches = tasks.filter(t => String(t.content || '').trim().toLowerCase() === qLower);
      if (exactMatches.length === 1) {
        this._pickFromDropdown(exactMatches[0]);
        return;
      }
      if (exactMatches.length > 1) {
        window.ModuleApp.Toast?.show(
          tr('modal.predecessorsAmbiguous', `存在多个同名任务“${q}”，请从下拉列表选择`, { name: q }),
          'error'
        );
        this._refreshDropdown();
        return;
      }
      window.ModuleApp.Toast?.show(
        tr('modal.predecessorsNotFound', `找不到前置任务：${q}`, { name: q }),
        'error'
      );
    },

    _pickFromDropdown(task) {
      const tasks = getTasks();
      if (this._currentTaskId && task.id === this._currentTaskId) {
        window.ModuleApp.Toast?.show(tr('modal.predecessorsSelf', '不能将任务自身设为前置任务'), 'error');
        return;
      }
      if (wouldCreateCycle(tasks, this._currentTaskId, task.id)) {
        window.ModuleApp.Toast?.show(tr('modal.predecessorsCycle', '所选前置任务会导致循环依赖'), 'error');
        return;
      }

      const { prefix } = splitInputTail(this._input.value, tasks);
      const name = String(task.content || '').trim();
      const original = this._selection;
      const resolvedPrefix = original && prefix.trim() === original.text.trim()
        ? { ids: original.ids }
        : parsePredecessorText(prefix, tasks, this._pickedIdByName, this._currentTaskId);
      this._pushPickedId(name, task.id);
      this._input.value = (prefix ? prefix + ' ' : '') + name + ' ';
      this._selection = resolvedPrefix.error ? null : {
        text: this._input.value, ids: [...new Set([...resolvedPrefix.ids, task.id])]
      };
      this.closeDropdown();
      this._syncStartDateForPredecessors();
      this._input.focus();
    },

    _syncStartDateForPredecessors(force = false) {
      const startEl = document.getElementById('taskStartDate');
      if (!startEl) return false;
      const parsed = this.resolve();
      if (parsed.error) return false;
      const ids = Array.isArray(parsed.ids) ? parsed.ids : [];
      const nextKey = predecessorSetKey(ids);
      if (ids.length === 0) {
        if (nextKey !== this._lastSyncedPredKey) this._lastSyncedPredKey = nextKey;
        return false;
      }
      const changed = nextKey !== this._lastSyncedPredKey;
      if (!force && !changed) return false;
      this._lastSyncedPredKey = nextKey;
      this._manualStartDate = false;
      const maxDl = getMaxDeadline(ids, getTasks());
      if (maxDl) {
        startEl.value = maxDl;
        window.ModuleApp.Modal?.updateDateBtns?.();
        return true;
      }
      return false;
    },

    _refreshDropdown() {
      if (!this._input || !this._dropdown) return;
      const tasks = getTasks();
      const pathMap = buildPathMap(tasks);
      const { query } = splitInputTail(this._input.value, tasks);
      const qLower = query.trim().toLowerCase();

      const scored = [];
      for (const t of tasks) {
        if (this._currentTaskId && t.id === this._currentTaskId) continue;
        if (wouldCreateCycle(tasks, this._currentTaskId, t.id)) continue;
        const path = pathMap.get(t.id) || '';
        const score = scoreTask(t, qLower, path.toLowerCase());
        if (score === null) continue;
        scored.push({ task: t, score, path });
      }

      scored.sort((a, b) => {
        if (a.score !== b.score) return a.score - b.score;
        const pc = a.path.localeCompare(b.path);
        if (pc !== 0) return pc;
        return String(a.task.content || '').localeCompare(String(b.task.content || ''));
      });

      this._dropdownItems = scored;
      this._activeIndex = -1;
      this._dropdown.replaceChildren();

      if (scored.length === 0) {
        const empty = document.createElement('div');
        empty.className = 'pred-dropdown-empty';
        empty.textContent = tr('modal.predecessorsNoMatch', '无匹配任务');
        this._dropdown.appendChild(empty);
      } else {
        scored.forEach((entry, idx) => {
          const item = document.createElement('div');
          item.className = 'pred-dropdown-item';
          item.setAttribute('role', 'option');
          item.dataset.id = entry.task.id;
          item.dataset.idx = String(idx);

          const titleEl = document.createElement('div');
          titleEl.className = 'pred-dropdown-name';
          titleEl.textContent = entry.task.content || '';
          item.appendChild(titleEl);

          const metaParts = [];
          if (entry.path && entry.path !== String(entry.task.content || '').trim()) {
            metaParts.push(entry.path);
          }
          if (entry.task.deadline) {
            metaParts.push(entry.task.deadline);
          }
          if (metaParts.length > 0) {
            const pathEl = document.createElement('div');
            pathEl.className = 'pred-dropdown-path';
            pathEl.textContent = metaParts.join(' · ');
            item.appendChild(pathEl);
          }

          this._dropdown.appendChild(item);
        });
      }

      this._positionDropdown();
      this._dropdown.hidden = false;
      this._dropdownOpen = true;
      this._input.setAttribute('aria-expanded', 'true');
    },

    _positionDropdown() {
      if (!this._input || !this._dropdown) return;
      const rect = this._input.getBoundingClientRect();
      this._dropdown.style.left = `${rect.left}px`;
      this._dropdown.style.top = `${rect.bottom + 4}px`;
      this._dropdown.style.width = `${rect.width}px`;
    },

    _updateActiveHighlight() {
      if (!this._dropdown) return;
      const items = this._dropdown.querySelectorAll('.pred-dropdown-item');
      items.forEach((el, idx) => {
        const active = idx === this._activeIndex;
        el.classList.toggle('active', active);
        if (active) el.scrollIntoView({ block: 'nearest' });
      });
    },

    // ===== 点选模式 =====
    startPickMode() {
      if (this._picking) return;
      this.closeDropdown();

      const tasks = getTasks();
      // 尽量预选当前已输入的有效前置任务
      this._pickSelectedIds = new Set();
      const parsed = this.resolve();
      if (parsed.ids) {
        for (const id of parsed.ids) this._pickSelectedIds.add(id);
      } else {
        // 如果输入有错误，退回到已通过下拉记录的合法队列 id
        for (const arr of this._pickedIdByName.values()) {
          for (const id of arr) {
            if (!wouldCreateCycle(tasks, this._currentTaskId, id)) {
              this._pickSelectedIds.add(id);
            }
          }
        }
      }

      this._picking = true;
      window.ModuleApp.Modal?.suspendTaskModal?.();
      window.ModuleApp.switchView?.('hierarchy');

      document.body.classList.add('pred-pick-mode');
      if (this._pickBar) this._pickBar.hidden = false;
      this._updatePickUI();

      // 绑定 capture 拦截器，防止选中/编辑/拖拽
      const vc = document.getElementById('viewContainer');
      this._captureClick = (e) => {
        if (!this._picking) return;
        // 允许展开/折叠节点以便找到深层子任务，并在重绘后恢复点选高亮
        if (e.target.closest('.task-toggle, [data-toggle]')) {
          setTimeout(() => { if (this._picking) this._updatePickUI(); }, 0);
          return;
        }
        const row = e.target.closest('.task-row[data-id]');
        if (!row) return;
        e.preventDefault();
        e.stopPropagation();
        this._togglePickId(row.dataset.id);
      };
      this._captureDblClick = (e) => {
        if (!this._picking) return;
        if (e.target.closest('.task-toggle, [data-toggle]')) return;
        const row = e.target.closest('.task-row[data-id]');
        if (!row) return;
        e.preventDefault();
        e.stopPropagation();
        const id = row.dataset.id;
        const tasksNow = getTasks();
        if (this._currentTaskId && id === this._currentTaskId) {
          window.ModuleApp.Toast?.show(tr('modal.predecessorsSelf', '不能将任务自身设为前置任务'), 'error');
          return;
        }
        if (wouldCreateCycle(tasksNow, this._currentTaskId, id)) {
          window.ModuleApp.Toast?.show(tr('modal.predecessorsCycle', '所选前置任务会导致循环依赖'), 'error');
          return;
        }
        this._pickSelectedIds.add(id);
        this.exitPickMode(true);
      };
      this._captureDragStart = (e) => {
        if (!this._picking) return;
        e.preventDefault();
        e.stopPropagation();
      };
      this._captureKeydown = (e) => {
        if (!this._picking) return;
        if (e.key === 'Escape') {
          e.preventDefault();
          e.stopPropagation();
          this.exitPickMode(false);
        } else if (e.key === 'Enter') {
          e.preventDefault();
          e.stopPropagation();
          this.exitPickMode(true);
        }
      };

      if (vc) {
        vc.addEventListener('click', this._captureClick, true);
        vc.addEventListener('dblclick', this._captureDblClick, true);
        vc.addEventListener('dragstart', this._captureDragStart, true);
      }
      window.addEventListener('keydown', this._captureKeydown, true);

      // 稍后刷新高亮，确保视图已渲染完毕
      requestAnimationFrame(() => this._updatePickUI());
    },

    _togglePickId(id) {
      const tasks = getTasks();
      if (this._currentTaskId && id === this._currentTaskId) {
        window.ModuleApp.Toast?.show(tr('modal.predecessorsSelf', '不能将任务自身设为前置任务'), 'error');
        return;
      }
      if (wouldCreateCycle(tasks, this._currentTaskId, id)) {
        window.ModuleApp.Toast?.show(tr('modal.predecessorsCycle', '所选前置任务会导致循环依赖'), 'error');
        return;
      }
      if (this._pickSelectedIds.has(id)) {
        this._pickSelectedIds.delete(id);
      } else {
        this._pickSelectedIds.add(id);
      }
      this._updatePickUI();
    },

    _updatePickUI() {
      const tasks = getTasks();
      if (this._pickCount) {
        this._pickCount.textContent = tr(
          'modal.predecessorsPickCount',
          `已选 ${this._pickSelectedIds.size} 项`,
          { count: this._pickSelectedIds.size }
        );
      }
      document.querySelectorAll('#viewContainer .task-row[data-id]').forEach(row => {
        const id = row.dataset.id;
        row.classList.toggle('pred-pick-selected', this._pickSelectedIds.has(id));
        const disabled = (this._currentTaskId && id === this._currentTaskId) || wouldCreateCycle(tasks, this._currentTaskId, id);
        row.classList.toggle('pred-pick-disabled', !!disabled);
      });
    },

    exitPickMode(confirm) {
      if (!this._picking) return;
      this._picking = false;

      const vc = document.getElementById('viewContainer');
      if (vc) {
        if (this._captureClick) vc.removeEventListener('click', this._captureClick, true);
        if (this._captureDblClick) vc.removeEventListener('dblclick', this._captureDblClick, true);
        if (this._captureDragStart) vc.removeEventListener('dragstart', this._captureDragStart, true);
      }
      if (this._captureKeydown) window.removeEventListener('keydown', this._captureKeydown, true);
      this._captureClick = null;
      this._captureDblClick = null;
      this._captureDragStart = null;
      this._captureKeydown = null;

      document.body.classList.remove('pred-pick-mode');
      if (this._pickBar) this._pickBar.hidden = true;
      document.querySelectorAll('#viewContainer .task-row').forEach(row => {
        row.classList.remove('pred-pick-selected', 'pred-pick-disabled');
      });

      if (confirm && this._input) {
        const tasks = getTasks();
        const byId = new Map(tasks.map(t => [t.id, t]));
        this._pickedIdByName = new Map();
        const names = [], ids = [];
        for (const id of this._pickSelectedIds) {
          const t = byId.get(id);
          if (!t) continue;
          const name = String(t.content || '').trim();
          if (!name) continue;
          names.push(name);
          ids.push(id);
          this._pushPickedId(name, t.id);
        }
        this._setSelection(ids, names);
        this._syncStartDateForPredecessors();
      }

      window.ModuleApp.Modal?.resumeTaskModal?.('#taskPredecessors');
    }
  };

  window.ModuleApp = window.ModuleApp || {};
  window.ModuleApp.PredecessorPicker = PredecessorPicker;
})();
