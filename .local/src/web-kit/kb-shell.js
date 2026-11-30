// <kb-shell>: a site's top bar and its tabs under group headings (README.md has the markup).
// The site renders the bar and the whole tab list as plain HTML; this element only adds the
// phone menu: a button that opens the list as a dropdown, and the open tab's name beside the
// brand. The open tab is the item with aria-current; a page that switches tabs without a load
// (agent-web's hash routes) just moves the attribute and the name follows.
// A site may also render a `.kb-apps` block of links to its sibling apps as a direct child; this
// element adds an Apps button that opens it as a dropdown. With no `.kb-apps` it does nothing.
class KbShell extends HTMLElement {
  #ready = false;
  #menu = null;
  #appsBtn = null;
  #cur = null;
  #nav = null;
  #watch = null;
  #onDoc = (e) => { if (!this.contains(e.target)) { this.toggle(false); this.toggleApps(false); } };
  #onKey = (e) => {
    if (e.key !== "Escape") return;
    const apps = this.hasAttribute("apps-open");
    this.toggle(false);
    this.toggleApps(false);
    if (apps) this.#appsBtn.focus();
  };

  connectedCallback() {
    document.addEventListener("click", this.#onDoc);
    document.addEventListener("keydown", this.#onKey);
    if (this.#ready) return;
    this.#ready = true;
    this.#setupApps();
    this.#setupNav();
  }

  #setupApps() {
    const apps = this.querySelector(":scope > .kb-apps");
    if (!apps) return;
    if (!apps.id) apps.id = "kb-apps";
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "kb-apps-btn";
    btn.textContent = "Apps";
    btn.setAttribute("aria-expanded", "false");
    btn.setAttribute("aria-controls", apps.id);
    btn.addEventListener("click", (e) => { e.stopPropagation(); this.toggleApps(); });
    apps.before(btn);
    // A pick closes the list and leaves focus on the button, not on a link that just went hidden;
    // tabbing out of the bar closes it too.
    apps.addEventListener("click", (e) => { if (e.target.closest("a")) { this.toggleApps(false); btn.focus(); } });
    this.addEventListener("focusout", (e) => { if (e.relatedTarget && !this.contains(e.relatedTarget)) this.toggleApps(false); });
    this.#appsBtn = btn;
  }

  #setupNav() {
    this.#nav = this.querySelector(".kb-nav");
    if (!this.#nav) return;
    if (!this.#nav.id) this.#nav.id = "kb-nav";
    const menu = document.createElement("button");
    menu.type = "button";
    menu.className = "kb-menu";
    menu.setAttribute("aria-label", "Menu");
    menu.setAttribute("aria-expanded", "false");
    menu.setAttribute("aria-controls", this.#nav.id);
    menu.innerHTML = '<span class="kb-bars"></span>';
    // A count the site keeps on the bar (agent-web's Needs you) rides on the button, so a
    // closed menu still says something waits.
    const badge = this.querySelector(".kb-menu-badge");
    if (badge) menu.append(badge);
    menu.addEventListener("click", (e) => { e.stopPropagation(); this.toggle(); });
    this.prepend(menu);
    this.#menu = menu;
    this.#cur = document.createElement("span");
    this.#cur.className = "kb-cur";
    (this.querySelector(".kb-brand") || menu).after(this.#cur);
    // A pick closes the menu; so does a tap outside the bar, Escape, or a tab change made
    // elsewhere (a hash route, a back gesture), which moves aria-current.
    this.#nav.addEventListener("click", (e) => { if (e.target.closest("a, button")) this.toggle(false); });
    this.#watch = new MutationObserver(() => { this.#label(); this.toggle(false); });
    this.#watch.observe(this.#nav, { subtree: true, attributes: true, attributeFilter: ["aria-current"] });
    this.#label();
  }

  disconnectedCallback() {
    document.removeEventListener("click", this.#onDoc);
    document.removeEventListener("keydown", this.#onKey);
  }

  // The two dropdowns share the space under the bar, so opening one closes the other.
  toggle(on = !this.hasAttribute("open")) {
    if (!this.#menu) return;
    if (on) this.toggleApps(false);
    this.toggleAttribute("open", on);
    this.#menu.setAttribute("aria-expanded", on ? "true" : "false");
  }

  toggleApps(on = !this.hasAttribute("apps-open")) {
    if (!this.#appsBtn) return;
    if (on) this.toggle(false);
    this.toggleAttribute("apps-open", on);
    this.#appsBtn.setAttribute("aria-expanded", on ? "true" : "false");
  }

  // The open tab's name: its data-title, else its first text (a count after it is not the name).
  #label() {
    const item = this.#nav.querySelector(":scope > [aria-current]");
    this.#cur.textContent = item ? (item.dataset.title || item.firstChild?.textContent || "").trim() : "";
  }
}

customElements.define("kb-shell", KbShell);
