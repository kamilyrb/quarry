import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/roboto-flex";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "material-symbols/rounded.css";
import "./styles/app.css";
import App from "./app/App";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
