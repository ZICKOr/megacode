package com.megacode.app;

import android.annotation.SuppressLint;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.view.View;
import android.webkit.WebChromeClient;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import androidx.appcompat.app.AppCompatActivity;

public class MainActivity extends AppCompatActivity {

    private WebView webView;
    private ProgressBar progressBar;
    private TextView offlineView;

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        // Create WebView programmatically
        webView = new WebView(this);
        webView.getSettings().setJavaScriptEnabled(true);
        webView.getSettings().setDomStorageEnabled(true);
        webView.getSettings().setCacheMode(WebSettings.LOAD_NO_CACHE);
        webView.getSettings().setBuiltInZoomControls(false);
        webView.getSettings().setDisplayZoomControls(false);
        webView.getSettings().setUserAgentString(WebSettings.DEFAULT_USER_AGENT);

        FrameLayout root = new FrameLayout(this);
        root.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        // Progress bar at top
        progressBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progressBar.setIndeterminate(false);
        progressBar.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, 4,
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT));
        root.addView(progressBar);

        // Offline view for when connection fails
        offlineView = new TextView(this);
        offlineView.setVisibility(View.GONE);
        offlineView.setPadding(32, 120, 32, 32);
        offlineView.setTextSize(16);
        offlineView.setGravity(android.view.Gravity.CENTER);
        offlineView.setText("MegaCode Mobile Bridge\n\n" +
                "Run in Termux:\n" +
                "  megacode gui --web\n\n" +
                "Then scan the terminal URL\n" +
                "or connect to http://127.0.0.1:19731");
        root.addView(offlineView);

        webView.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        root.addView(webView);

        setContentView(root);

        webView.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onProgressChanged(WebView view, int newProgress) {
                super.onProgressChanged(view, newProgress);
                progressBar.setProgress(newProgress);
                if (newProgress == 100) {
                    progressBar.setVisibility(View.GONE);
                }
            }
        });

        webView.setWebViewClient(new WebViewClient() {
            @Override
            public void onPageStarted(WebView view, String url, Bitmap favicon) {
                progressBar.setVisibility(View.VISIBLE);
                offlineView.setVisibility(View.GONE);
                super.onPageStarted(view, url, favicon);
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                super.onPageFinished(view, url);
                progressBar.setVisibility(View.GONE);
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                String url = request.getUrl() != null ? request.getUrl().toString() : "";
                if (url.startsWith("http://127.0.0.1:") || url.startsWith("localhost:")) {
                    view.loadUrl(url);
                    return true;
                }
                // External links open in browser
                android.content.Intent intent = new android.content.Intent(android.content.Intent.ACTION_VIEW,
                        android.net.Uri.parse(url));
                startActivity(intent);
                return true;
            }
        });

        // Probe preferred ports 19731-19741, then try 0 (random)
        for (int port = 19731; port <= 19741; port++) {
            try {
                java.net.Socket socket = new java.net.Socket("127.0.0.1", port);
                socket.close();
                loadUrl(port);
                return;
            } catch (Exception e) {
                // Port not listening, try next
            }
        }

        // If none of the preferred ports work, show offline page and poll
        loadOffline();
    }

    private void loadUrl(int port) {
        webView.loadUrl("http://127.0.0.1:" + port + "/");
    }

    private void loadOffline() {
        webView.loadDataWithBaseURL(null,
                "<!DOCTYPE html><html><head><meta charset='utf-8'><title>MegaCode</title>" +
                        "<style>body{font-family:sans-serif;margin:40px;text-align:center}" +
                        ".btn{display:inline-block;margin:10px;padding:12px 24px;background:#6200ee;color:#fff;border-radius:4px;text-decoration:none}" +
                        ".btn:hover{background:#3700b3}.note{margin-top:24px;color:#666;font-size:14px}</style></head>" +
                        "<body><h1>MegaCode Mobile Bridge</h1>" +
                        "<p>Start the server in Termux first:</p>" +
                        "<code>pkg install -y rust clang git</code><br>" +
                        "<code>curl -fsSL https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.sh | bash</code><br>" +
                        "<a class='btn' href='tel:'>Run megacode gui --web</a>" +
                        "<div class='note'>The server probes ports 19731-19741 automatically.</div>" +
                        "</body></html>",
                "text/html", "UTF-8", null);
    }

    @Override
    public void onBackPressed() {
        if (webView.canGoBack()) {
            webView.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        if (webView != null) {
            webView.destroy();
        }
        super.onDestroy();
    }
}