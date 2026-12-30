// クリップボードが使えない環境では、ボタンを出さない
if (navigator.clipboard) {
  for (const button of document.querySelectorAll(".command button")) {
    const label = button.textContent;
    let timer;
    button.hidden = false;
    button.setAttribute("aria-live", "polite");
    button.addEventListener("click", async () => {
      await navigator.clipboard.writeText(button.previousElementSibling.textContent);
      button.textContent = button.dataset.copied;
      clearTimeout(timer);
      timer = setTimeout(() => (button.textContent = label), 2000);
    });
  }
}
