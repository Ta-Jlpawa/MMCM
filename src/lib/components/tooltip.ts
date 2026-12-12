import type { Action } from "svelte/action";
import { motionDuration } from "./motion";
import "./tooltip.css";

type Hint = { node: HTMLElement; text: string };
const hints = new Map<HTMLElement, Hint>();
let popup: HTMLDivElement | undefined;
let active: Hint | undefined;
let hovered: Hint | undefined;
let focused: Hint | undefined;
let pointer: { x: number; y: number } | undefined;
let pointerHint: Hint | undefined;
let overPopup = false;
let showTimer: ReturnType<typeof setTimeout> | undefined;
let pendingHint: Hint | undefined;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let animation: Animation | undefined;
let revision = 0;
const tooltipId = "mmcm-tooltip";

function description(hint: Hint, enabled: boolean) {
  const ids = new Set(
    (hint.node.getAttribute("aria-describedby") || "")
      .split(/\s+/)
      .filter(Boolean),
  );
  if (enabled) ids.add(tooltipId);
  else ids.delete(tooltipId);
  if (ids.size) hint.node.setAttribute("aria-describedby", [...ids].join(" "));
  else hint.node.removeAttribute("aria-describedby");
}

function position(node: HTMLElement) {
  if (!popup) return;
  const rect = node.getBoundingClientRect();
  const size = popup.getBoundingClientRect();
  const point = active === pointerHint ? pointer : undefined;
  const left = point ? point.x + 12 : rect.left + (rect.width - size.width) / 2;
  const below = point ? point.y + 20 : rect.bottom + 8;
  const above = point ? point.y - size.height - 12 : rect.top - size.height - 8;
  const flipped =
    point && left + size.width > innerWidth - 8
      ? point.x - size.width - 12
      : left;
  popup.style.left = `${Math.max(8, Math.min(flipped, innerWidth - size.width - 8))}px`;
  popup.style.top = `${Math.max(8, Math.min(below + size.height <= innerHeight - 8 ? below : above, innerHeight - size.height - 8))}px`;
}

function fade(visible: boolean) {
  if (!popup) return;
  const element = popup;
  const token = ++revision;
  const opacity = getComputedStyle(element).opacity;
  animation?.cancel();
  const duration = motionDuration(visible ? "menu" : "feedback");
  animation = element.animate([{ opacity }, { opacity: visible ? 1 : 0 }], {
    duration,
    easing: "ease-out",
    fill: "forwards",
  });
  void animation.finished
    .then(() => {
      if (!visible && token === revision) {
        element.hidePopover();
        if (active) description(active, false);
        active = undefined;
        overPopup = false;
      }
    })
    .catch(() => {
      /* 新的悬停状态接管过渡。 */
    });
}

function hide() {
  clearTimeout(showTimer);
  pendingHint = undefined;
  clearTimeout(hideTimer);
  if (popup?.matches(":popover-open")) fade(false);
}

function ensurePopup() {
  if (popup) return popup;
  popup = document.createElement("div");
  popup.id = tooltipId;
  popup.className = "app-tooltip";
  popup.setAttribute("role", "tooltip");
  popup.setAttribute("popover", "manual");
  document.body.append(popup);
  return popup;
}

function show(hint: Hint) {
  if (
    !hint.text ||
    hints.get(hint.node) !== hint ||
    !hint.node.isConnected ||
    !hint.node.getClientRects().length
  )
    return;
  const element = ensurePopup();
  if (active && active !== hint) description(active, false);
  active = hint;
  element.textContent = hint.text;
  // 模态窗口外的节点会被浏览器设为不可交互，浮层随触发元素挂到当前窗口内。
  const host = hint.node.closest("dialog[open]") || document.body;
  if (element.parentElement !== host) {
    if (element.matches(":popover-open")) element.hidePopover();
    host.append(element);
  }
  if (!element.matches(":popover-open")) {
    animation?.cancel();
    element.showPopover();
  }
  description(hint, true);
  position(hint.node);
  fade(true);
}

function schedule(hint: Hint, delay: number) {
  clearTimeout(showTimer);
  clearTimeout(hideTimer);
  if (active && active !== hint) hide();
  pendingHint = hint;
  showTimer = setTimeout(() => {
    pendingHint = undefined;
    show(hint);
  }, active === hint ? 0 : delay);
}

function leave() {
  clearTimeout(showTimer);
  pendingHint = undefined;
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => {
    if (active && !overPopup && active !== hovered && active !== focused)
      hide();
  }, 100);
}

function find(target: EventTarget | null) {
  return target instanceof Element
    ? hints.get(target.closest<HTMLElement>("[data-tooltip]")!)
    : undefined;
}

// 只检查当前指向元素中的文字/图标，不把布局撑出的空白算作提示区域。
function hitsContent(hint: Hint, x: number, y: number) {
  if (hint.node.hasAttribute("data-tooltip-area")) return true;
  const root =
    hint.node.querySelector<HTMLElement>("[data-tooltip-content]") || hint.node;
  function visible(rect: DOMRect, element: Element) {
    let left = rect.left,
      right = rect.right,
      top = rect.top,
      bottom = rect.bottom;
    for (
      let parent: Element | null = element;
      parent;
      parent = parent.parentElement
    ) {
      const style = getComputedStyle(parent);
      if (style.visibility === "hidden" || style.display === "none")
        return false;
      const bounds = parent.getBoundingClientRect();
      if (style.overflowX !== "visible") {
        left = Math.max(left, bounds.left);
        right = Math.min(right, bounds.right);
      }
      if (style.overflowY !== "visible") {
        top = Math.max(top, bounds.top);
        bottom = Math.min(bottom, bounds.bottom);
      }
      // 外层命中由浏览器负责；继续裁剪祖先会误伤逃逸滚动容器的 fixed 控件。
      if (parent === hint.node) break;
    }
    return (
      right > left &&
      bottom > top &&
      x >= left &&
      x <= right &&
      y >= top &&
      y <= bottom
    );
  }
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  for (let text = walker.nextNode(); text; text = walker.nextNode()) {
    const value = text.textContent || "";
    const start = value.search(/\S/);
    if (start < 0 || !text.parentElement) continue;
    range.setStart(text, start);
    range.setEnd(text, value.trimEnd().length);
    for (const rect of range.getClientRects())
      if (visible(rect, text.parentElement)) return true;
  }
  for (const image of root.querySelectorAll("svg, img")) {
    for (const rect of image.getClientRects())
      if (visible(rect, image)) return true;
  }
  return (
    root.matches("input, textarea, select") &&
    visible(root.getBoundingClientRect(), root)
  );
}

function pointerMove(event: PointerEvent) {
  if (event.pointerType === "touch" || popup?.contains(event.target as Node))
    return;
  const hint = find(event.target);
  if (hint && hitsContent(hint, event.clientX, event.clientY)) {
    pointer = { x: event.clientX, y: event.clientY };
    pointerHint = hint;
    if (hovered !== hint) {
      hovered = hint;
      schedule(hint, 350);
    } else if (active === hint && popup?.matches(":popover-open"))
      position(hint.node);
  } else if (hovered) {
    hovered = undefined;
    leave();
  }
}
function pointerOver(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  if (popup?.contains(event.target as Node)) {
    overPopup = true;
    clearTimeout(hideTimer);
    return;
  }
  pointerMove(event);
}
function pointerOut(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  if (popup?.contains(event.target as Node)) {
    if (!popup.contains(event.relatedTarget as Node)) {
      overPopup = false;
      leave();
    }
    return;
  }
  const hint = find(event.target);
  if (hint && hint !== find(event.relatedTarget)) {
    if (hovered === hint) hovered = undefined;
    leave();
  }
}
function focusIn(event: FocusEvent) {
  const hint = find(event.target);
  if (
    hint &&
    event.target instanceof Element &&
    event.target.matches(":focus-visible")
  ) {
    focused = hint;
    pointerHint = undefined;
    schedule(hint, 150);
  }
}
function focusOut(event: FocusEvent) {
  if (focused && find(event.target) === focused) {
    focused = undefined;
    leave();
  }
}
function escape(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  clearTimeout(showTimer);
  pendingHint = undefined;
  if (popup?.matches(":popover-open")) {
    event.preventDefault();
    event.stopPropagation();
    hide();
  }
}
function dismiss(event: Event) {
  if (event.target instanceof Node && popup?.contains(event.target)) return;
  // 键盘聚焦引起的自动滚动不能吞掉尚未显示的说明；已显示的提示仍随滚动收起。
  const pendingFocus =
    event.type === "scroll" &&
    pendingHint === focused &&
    focused?.node === document.activeElement
      ? focused
      : undefined;
  hide();
  if (pendingFocus) schedule(pendingFocus, 150);
}

function listen(add: boolean) {
  function documentListener<K extends keyof DocumentEventMap>(
    type: K,
    listener: (event: DocumentEventMap[K]) => void,
  ) {
    if (add) document.addEventListener(type, listener, true);
    else document.removeEventListener(type, listener, true);
  }
  const method = add ? "addEventListener" : "removeEventListener";
  documentListener("pointerover", pointerOver);
  documentListener("pointerout", pointerOut);
  documentListener("pointermove", pointerMove);
  documentListener("focusin", focusIn);
  documentListener("focusout", focusOut);
  documentListener("keydown", escape);
  documentListener("pointerdown", dismiss);
  documentListener("scroll", dismiss);
  documentListener("close", dismiss);
  window[method]("resize", dismiss);
  window[method]("blur", dismiss);
}

// 所有提示共用一个顶层浮层，不为列表中的每一项创建隐藏弹窗。
export const tooltip: Action<HTMLElement, string | null | undefined> = (
  node,
  text,
) => {
  if (!hints.size) listen(true);
  const hint = { node, text: text?.trim() || "" };
  hints.set(node, hint);
  const update = (value: string | null | undefined) => {
    hint.text = value?.trim() || "";
    if (hint.text) node.setAttribute("data-tooltip", hint.text);
    else node.removeAttribute("data-tooltip");
    if (active === hint) {
      if (hint.text) {
        popup!.textContent = hint.text;
        position(node);
      } else hide();
    }
  };
  update(text);
  return {
    update,
    destroy() {
      hints.delete(node);
      node.removeAttribute("data-tooltip");
      description(hint, false);
      if (hovered === hint) hovered = undefined;
      if (focused === hint) focused = undefined;
      if (pointerHint === hint) {
        pointerHint = undefined;
        pointer = undefined;
      }
      if (active === hint) hide();
      if (!hints.size) {
        listen(false);
        clearTimeout(showTimer);
        pendingHint = undefined;
        clearTimeout(hideTimer);
        revision++;
        animation?.cancel();
        popup?.remove();
        popup = undefined;
        active = undefined;
        overPopup = false;
      }
    },
  };
};
