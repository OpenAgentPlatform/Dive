import React from "react"

interface HtmlPreviewProps {
  html: string
}

const HtmlPreview: React.FC<HtmlPreviewProps> = ({ html }) => {
  return (
    <iframe
      className="html-preview"
      // Opaque origin: scripts may run, but cannot reach the app, its IPC
      // bridge, or the local API. allow-same-origin would cancel the sandbox.
      sandbox="allow-scripts"
      title="HTML Preview"
      srcDoc={html}
    />
  )
}

export default React.memo(HtmlPreview)
