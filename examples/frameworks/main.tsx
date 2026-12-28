import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { createApp } from "vue";
import { ReactCanvas } from "./ReactCanvas";
import VueCanvas from "./VueCanvas.vue";

const react = createRoot(document.querySelector("#react")!);
react.render(
  <StrictMode>
    <ReactCanvas />
  </StrictMode>,
);
const vue = createApp(VueCanvas);
vue.mount("#vue");

export function unmount() {
  react.unmount();
  vue.unmount();
}
