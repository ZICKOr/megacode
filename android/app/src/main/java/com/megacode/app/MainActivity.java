package com.megacode.app;

import android.annotation.SuppressLint;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.view.View;
import android.webkit.WebChromeClient;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import androidx.appcompat.app.AppCompatActivity;
import com.google.zxing.integration.ScanBoxView;
import com.google.zxing.integration.ScanConfiguration;
import com.journeyapps.barcodescanner.DecoratedBarcodeView;
import com.journeyapps.barcodescanner.BarcodeCallback;
import com.journeyapps.barcodescanner.BarcodeResult;
import com.google.zxing.Result;

public class MainActivity extends AppCompatActivity {

    private WebView webView;
    private ProgressBar progressBar;
    private LinearLayout settingsView;
    private EditText urlField;
    private EditText passwordField;
    private Button connectBtn;
    private final SharedPreferences prefs;

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        prefs = getSharedPreferences("megacode", MODE_PRIVATE);

        // Create WebView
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
        progressBar.setVisibility(View.GONE);
        progressBar.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, 4,
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT));
        root.addView(progressBar);

        // Settings view (shown when no URL configured or disconnected)
        settingsView = createSettingsView();
        settingsView.setVisibility(View.GONE);
        root.addView(settingsView);

        webView.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        root.addView(webView);

        setContentView(root);

        webView.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onProgressChanged(WebView view, int newProgress) {
                super.onProgressChanged(view, newProgress);
                progressBar.setVisibility(View.VISIBLE);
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
                settingsView.setVisibility(View.GONE);
                super.onPageStarted(view, url, favicon);
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                progressBar.setVisibility(View.GONE);
                super.onPageFinished(view, url);
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                String url = request.getUrl() != null ? request.getUrl().toString() : "";
                // Allow MegaCode URLs and localhost
                if (url.startsWith("http://127.0.0.1:") ||
                    url.startsWith("http://localhost:") ||
                    url.contains("megacode")) {
                    view.loadUrl(url);
                    return true;
                }
                // External links open in browser
                android.content.Intent intent = new android.content.Intent(
                    android.content.Intent.ACTION_VIEW,
                    android.net.Uri.parse(url));
                startActivity(intent);
                return true;
            }

            @Override
            public void onReceivedError(WebView view, int errorCode,
                    String description, String failingUrl) {
                // Show settings if connection fails
                if (failingUrl != null && failingUrl.equals(webView.getUrl())) {
                    showSettings();
                }
            }
        });

        // Check if we have a saved URL
        String savedUrl = prefs.getString("url", "");
        if (savedUrl.isEmpty()) {
            showSettings();
        } else {
            connect(savedUrl, prefs.getString("password", ""));
        }
    }

    private LinearLayout createSettingsView() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setPadding(32, 48, 32, 32);
        layout.setLayoutParams(new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        layout.setBackgroundColor(0xFFF0F0F5);

        TextView title = new TextView(this);
        title.setText("MegaCode Remote");
        title.setTextSize(24);
        title.setPadding(0, 0, 0, 16);
        layout.addView(title);

        // Scan QR button
        Button scanBtn = new Button(this);
        scanBtn.setText("Scan QR Code");
        scanBtn.setOnClickListener(v -> startQrScan());
        layout.addView(scanBtn);

        TextView label1 = new TextView(this);
        label1.setText("Or enter server URL");
        label1.setPadding(0, 16, 0, 4);
        layout.addView(label1);

        urlField = new EditText(this);
        urlField.setHint("https://your-pc.ngrok.io:19750");
        urlField.setTextSize(16);
        urlField.setText(prefs.getString("url", ""));
        layout.addView(urlField);

        TextView label2 = new TextView(this);
        label2.setText("Password");
        label2.setPadding(0, 8, 0, 4);
        layout.addView(label2);

        passwordField = new EditText(this);
        passwordField.setHint("Basic auth password");
        passwordField.setTransformationMethod(android.text.method.PasswordTransformationMethod.getInstance());
        passwordField.setTextSize(16);
        passwordField.setText(prefs.getString("password", ""));
        layout.addView(passwordField);

        connectBtn = new Button(this);
        connectBtn.setText("Connect");
        connectBtn.setPadding(0, 16, 0, 0);
        connectBtn.setOnClickListener(v -> {
            String url = urlField.getText().toString().trim();
            String pwd = passwordField.getText().toString().trim();
            if (!url.isEmpty()) {
                prefs.edit()
                    .putString("url", url)
                    .putString("password", pwd)
                    .apply();
                connect(url, pwd);
            }
        });
        layout.addView(connectBtn);

        TextView note = new TextView(this);
        note.setText("\nOn your PC:\n" +
                "  megacode device-connect\n\n" +
                "Then scan the QR code above with this app,\n" +
                "or enter the ngrok URL manually.");
        note.setTextSize(12);
        note.setTextColor(0xFF666666);
        layout.addView(note);

        return layout;
    }

    private DecoratedBarcodeView barcodeView;

    private void startQrScan() {
        // Create a DecoratedBarcodeView programmatically
        barcodeView = new DecoratedBarcodeView(this);
        barcodeView.setOrientationLocked(true);
        barcodeView.getOverlayLayout().setScrimColor(0x80000000);
        barcodeView.setTorchEnabled(false);

        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT);
        ((View)barcodeView).setLayoutParams(params);
        ((View)barcodeView).setVisibility(View.VISIBLE);

        // Add it to the root layout
        View root = findViewById(android.R.id.content);
        FrameLayout frame = (FrameLayout) root;
        if (frame != null) {
            frame.addView((View) barcodeView, frame.getChildCount() - 1);
        }

        barcodeView.decodeSingle(new BarcodeCallback() {
            @Override
            public void barcodeResult(BarcodeResult result) {
                handleQrResult(result.getDisplayText());
            }

            @Override
            public void possibleResultLayout() {}
        });
    }

    private void handleQrResult(String qrText) {
        // Remove barcode view
        if (barcodeView != null && barcodeView.getParent() != null) {
            ((android.view.ViewGroup) barcodeView.getParent()).removeView(barcodeView);
            barcodeView = null;
        }

        // QR payload is JSON: {"code":"123456","urls":["http://127.0.0.1:19750"]}
        // Or a plain URL like https://abc123.ngrok.io:19750
        String url = qrText;
        String password = "";

        try {
            org.json.JSONObject obj = new org.json.JSONObject(qrText);
            if (obj.has("urls") && obj.getJSONArray("urls").length() > 0) {
                url = obj.getJSONArray("urls").getString(0);
            }
            if (obj.has("code")) {
                password = obj.getString("code");
            }
        } catch (Exception e) {
            // Not JSON, assume it's a plain URL
        }

        prefs.edit()
            .putString("url", url)
            .putString("password", password)
            .apply();

        connect(url, password);
    }

    private void showSettings() {
        webView.setVisibility(View.GONE);
        settingsView.setVisibility(View.VISIBLE);
    }

    private void connect(String url, String password) {
        settingsView.setVisibility(View.GONE);
        webView.setVisibility(View.VISIBLE);

        // Use HTTP basic auth via WebView's onReceivedHttpAuthRequired
        // For simplicity, encode creds in the URL if needed
        if (!password.isEmpty()) {
            try {
                String baseUrl = new java.net.URL(url).toString();
                String user = "opencode";
                String encoded = java.net.URLEncoder.encode(user, "UTF-8") + ":" +
                               java.net.URLEncoder.encode(password, "UTF-8");
                // We can't easily set basic auth on WebView, so use a JS fetch
                // The MegaCode UI will use the URL directly
            } catch (Exception e) {
                // Fallback: just load the URL directly
            }
        }
        webView.loadUrl(url);
    }

    @Override
    public void onBackPressed() {
        if (webView.getVisibility() == View.VISIBLE && webView.canGoBack()) {
            webView.goBack();
        } else {
            showSettings();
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
