const controls = document.querySelector(".terminal-controls");
if (controls) {
  controls.hidden = false;
  const buttons = Array.from(controls.querySelectorAll("button"));
  for (const button of buttons) {
    button.addEventListener("click", () => {
      for (const item of buttons) {
        const selected = item === button;
        item.setAttribute("aria-pressed", String(selected));
        document.getElementById(item.getAttribute("aria-controls")).hidden = !selected;
      }
    });
  }
}

const outline = document.querySelector(".outline");
if (outline) {
  for (const section of document.querySelectorAll(".prose h2[id]")) {
    const link = document.createElement("a");
    link.href = "#" + encodeURIComponent(section.id);
    link.textContent = section.textContent;
    outline.append(link);
    outline.hidden = false;
  }
}

for (const table of document.querySelectorAll(".prose table")) {
  const wrapper = document.createElement("div");
  wrapper.className = "table-scroll";
  table.before(wrapper);
  wrapper.append(table);
}
